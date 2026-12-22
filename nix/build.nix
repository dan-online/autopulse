{
  self,
  pkgs,
  rust,
  crane,
}:
let
  inherit (pkgs) lib;
  version = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).workspace.package.version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../.cargo
      ../src
      ../crates
      ../assets
      ../README.md
    ];
  };
  craneLib = (crane.mkLib pkgs).overrideToolchain rust;
  cargoVendorDir = craneLib.vendorCargoDeps { inherit src; };
  mkBuild =
    packageSet: databases:
    let
      static = packageSet.stdenv.hostPlatform.isStatic;
      toolchainFor =
        p:
        (p.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml).override {
          targets = lib.optional static packageSet.stdenv.hostPlatform.rust.rustcTarget;
        };
      toolchain = toolchainFor pkgs;
      builder = (crane.mkLib packageSet).overrideToolchain toolchainFor;
      # The binaries that ship build the upstream sources bundled with the crates: nixpkgs'
      # libpq looks for sockets in /run/postgresql instead of /tmp, and its OpenSSL reads
      # its configuration from /nix/store.
      databaseFeatures = map (database: database + lib.optionalString static "-vendored") databases;
      commonArgs = {
        inherit src version cargoVendorDir;
        pname = "autopulse";
        strictDeps = true;
        cargoExtraArgs = "--locked --workspace --no-default-features --features ${lib.concatStringsSep "," databaseFeatures}";
        nativeBuildInputs = [
          pkgs.pkg-config
          pkgs.cmake
        ]
        # The bundled OpenSSL configures itself with Perl.
        ++ lib.optional static pkgs.perl;
        buildInputs = lib.optionals (!static) (
          lib.attrVals databases {
            postgres = packageSet.libpq;
            inherit (packageSet) sqlite;
          }
        );
        env = {
          # Embedded standard-library source paths must not retain the toolchain.
          RUSTFLAGS = "--remap-path-prefix=${toolchain}=/rustc";
        }
        // lib.optionalAttrs static {
          CARGO_BUILD_TARGET = packageSet.stdenv.hostPlatform.rust.rustcTarget;
        };
      };
      cargoArtifacts = builder.buildDepsOnly (
        commonArgs
        // {
          buildPhaseCargoCommand = "cargoWithProfile build ${commonArgs.cargoExtraArgs}";
          doCheck = false;
        }
      );
      appArgs = commonArgs // {
        inherit cargoArtifacts;
        env = commonArgs.env // {
          # The flake source has no tags for `git describe`, and the UI shows this string.
          GIT_REVISION = "v${version}-${self.shortRev or self.dirtyShortRev or "unknown"}";
        };
      };
      ciArgs = commonArgs // {
        CARGO_PROFILE = "ci";
      };
      checkArgs = ciArgs // {
        cargoArtifacts = builder.buildDepsOnly (
          ciArgs
          // {
            # Only Clippy reuses `cargo check` output, and static builds are not linted.
            buildPhaseCargoCommand = lib.optionalString (
              !static
            ) "cargoWithProfile check ${commonArgs.cargoExtraArgs} --all-targets";
          }
        );
      };
      testArtifacts = builder.mkCargoDerivation (
        checkArgs
        // {
          pnameSuffix = "-test-artifacts";
          buildPhaseCargoCommand = "cargoWithProfile test ${commonArgs.cargoExtraArgs} --no-run";
          doCheck = false;
          doInstallCargoArtifacts = true;
        }
      );
      testArgs = checkArgs // {
        cargoArtifacts = testArtifacts;
        env = checkArgs.env // {
          SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
        };
      };
    in
    {
      package = builder.buildPackage (
        appArgs
        // {
          # Nextest and doctests are separate, cacheable checks.
          doCheck = false;
          disallowedReferences = [ toolchain ];
        }
        // lib.optionalAttrs static {
          postFixup = ''
            ${pkgs.binutils}/bin/readelf --program-headers "$out/bin/autopulse" > headers
            ${pkgs.binutils}/bin/readelf --dynamic "$out/bin/autopulse" > dynamic
            if grep INTERP headers || grep NEEDED dynamic; then
              echo "autopulse is not fully static" >&2
              exit 1
            fi
          '';
        }
      );
      nextest = builder.cargoNextest (
        testArgs
        // {
          doInstallCargoArtifacts = false;
        }
      );
      doctests = builder.cargoTest (
        testArgs
        // {
          cargoTestExtraArgs = "--doc";
          doInstallCargoArtifacts = false;
        }
      );
      clippy = builder.cargoClippy (
        checkArgs
        // {
          cargoClippyExtraArgs = "-- --deny warnings";
          doInstallCargoArtifacts = false;
        }
      );
      database = builder.mkCargoDerivation (
        checkArgs
        // {
          pnameSuffix = "-database-check";
          buildPhaseCargoCommand = "cargoWithProfile check --locked -p autopulse-database --no-default-features --features ${lib.concatStringsSep "," databaseFeatures}";
          doCheck = false;
          doInstallCargoArtifacts = false;
        }
      );
      postgresTest = builder.cargoTest (
        testArgs
        // {
          cargoTestExtraArgs = "--lib postgres_ -- --ignored --test-threads=1";
          doInstallCargoArtifacts = false;
          nativeBuildInputs = commonArgs.nativeBuildInputs ++ [ pkgs.postgresql_19 ];
          preCheck = ''
            export PGDATA="$TMPDIR/postgres"
            export PGHOST="$TMPDIR"
            export PGUSER=postgres
            initdb --username="$PGUSER" --auth=trust --encoding=UTF8 --no-locale
            pg_ctl -l "$TMPDIR/postgres.log" -o "-k $PGHOST -c listen_addresses=" -w start
            stopPostgres() { pg_ctl -m fast -w stop; }
            exitHooks+=(stopPostgres)
            failureHooks+=(stopPostgres)
            createdb autopulse_test
            export AUTOPULSE_TEST_POSTGRES_URL="postgresql:///autopulse_test?host=$PGHOST&user=$PGUSER"
          '';
        }
      );
      docs = builder.cargoDoc (
        checkArgs
        // {
          postInstall = ''
            echo '<meta http-equiv="refresh" content="0;url=/autopulse/index.html">' > "$out/share/doc/index.html"
            rm -f "$out/share/doc/.lock"
          '';
        }
      );
    };
  featureSets = {
    full = [
      "postgres"
      "sqlite"
    ];
    postgres = [ "postgres" ];
    sqlite = [ "sqlite" ];
  };
  variants = lib.mapAttrs (_: mkBuild pkgs) featureSets;
  # Release assets and the Alpine images ship these, so they need no shared libraries.
  staticVariants = lib.mapAttrs' (
    name: features: lib.nameValuePair "static-${name}" (mkBuild pkgs.pkgsStatic features)
  ) featureSets;
  allVariants = variants // staticVariants;
in
{
  packages = lib.mapAttrs (_: build: build.package) allVariants // {
    default = variants.full.package;
    docs = variants.full.docs;
  };
  checks =
    lib.concatMapAttrs (name: build: {
      "test-${name}" = build.nextest;
      "doctest-${name}" = build.doctests;
    }) allVariants
    // lib.mapAttrs' (name: build: lib.nameValuePair "clippy-${name}" build.clippy) variants
    // {
      fmt = craneLib.cargoFmt { inherit src; };
      docs = variants.full.docs;
      postgres-integration = variants.full.postgresTest;
      database-postgres = variants.postgres.database;
      database-sqlite = variants.sqlite.database;
    };
}
