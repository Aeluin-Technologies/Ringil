{
  description = "Ringil embedded robotics and isolated telemetry simulation";

  nixConfig = {
    extra-substituters = [
      "https://ros.cachix.org"
      "https://cache.nixos-cuda.org"
      "https://nix-community.cachix.org"
      "https://anduril.cachix.org"
    ];
    extra-trusted-public-keys = [
      "ros.cachix.org-1:dSyZxI8geDCJrwgvCOHDoAfOm5sV1wCPjBkKL+38Rvo="
      "cache.nixos-cuda.org:74DUi4Ye579gUqzH4ziL9IyiJBlDpMRn9MBN8oNan9M="
      "nix-community.cachix.org-1:mB9FSh9qf2dCimDSUo8Zy7bkq5CX+/rkCWyvRCYg3Fs="
      "anduril.cachix.org-1:69Y9YpYAsH9zDsqLaoW6NfO9U66TirFvJ0S69v4IioI="
    ];
  };

  inputs = {
    jetpack-nixos.url = "github:anduril/jetpack-nixos/master";
    jetpack-nixos.inputs.nixpkgs.follows = "nixpkgs";
    nix-ros-overlay.url = "github:lopsided98/nix-ros-overlay";
    nixpkgs.follows = "nix-ros-overlay/nixpkgs";
    disko.url = "github:nix-community/disko";
    disko.inputs.nixpkgs.follows = "nixpkgs";
    rust-overlay.url = "github:oxalica/rust-overlay";
    rust-overlay.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = {
    self,
    nixpkgs,
    jetpack-nixos,
    disko,
    nix-ros-overlay,
    ...
  } @ inputs: let
    supportedSystems = ["aarch64-linux" "aarch64-darwin"];
    forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    formatterFor = system: inputs.rust-overlay.lib.mkRustBin {} nixpkgs.legacyPackages.${system};
    rustfmtFor = system: (formatterFor system).nightly."2026-08-21".rustfmt-preview;

    galadrilConfig = {
      endpoint = let
        env = builtins.getEnv "GALADRIL_ENDPOINT";
      in
        if env != ""
        then env
        else "localhost:51820";
      publicKey = let
        env = builtins.getEnv "GALADRIL_PUBKEY";
      in
        if env != ""
        then env
        else "";
    };

    sharedNixConfig = {
      nix.settings = {
        experimental-features = ["nix-command" "flakes"];
        substituters = [
          "https://cache.nixos.org"
          "https://ros.cachix.org"
          "https://anduril.cachix.org"
        ];
        trusted-public-keys = [
          "cache.nixos.org-1:6NCHdD59X431o0gWypbMrAURkbJ16ZPMQFGspcDShjY="
          "ros.cachix.org-1:dSyZxI8geDCJrwgvCOHDoAfOm5sV1wCPjBkKL+38Rvo="
          "anduril.cachix.org-1:69Y9YpYAsH9zDsqLaoW6NfO9U66TirFvJ0S69v4IioI="
        ];
        trusted-users = ["root" "@wheel"];
      };
    };

    mkDrone = {
      hostname,
      profile,
      system,
      isSim ? false,
      signing ? false,
    }:
      nixpkgs.lib.nixosSystem {
        inherit system;
        specialArgs = {inherit inputs galadrilConfig;};
        modules =
          [
            nix-ros-overlay.nixosModules.default
            disko.nixosModules.disko

            {
              nixpkgs.config.allowUnfree = true;
              nixpkgs.overlays = [
                inputs.nix-ros-overlay.overlays.default
                inputs.jetpack-nixos.overlays.default
              ];
            }

            sharedNixConfig
            {ringil.tegra.signing.enable = signing;}

            ./infrastructure/nix/modules/core/env.nix
            ./infrastructure/nix/modules/core/filesystems.nix
            ./infrastructure/nix/modules/ringil/ros2.nix
            ./infrastructure/nix/modules/network/galadril-link.nix
            ./infrastructure/nix/modules/security/users.nix
            ./infrastructure/nix/modules/observability/metrics.nix
            ./infrastructure/nix/modules/observability/logs.nix
            ./infrastructure/nix/modules/ringil/service.nix

            ./infrastructure/nix/machines/${profile}/default.nix
          ]
          ++ (
            if isSim
            then [
              {
                networking.hostName = hostname;
                boot.loader.systemd-boot.enable = true;
                boot.loader.efi.canTouchEfiVariables = true;
              }
            ]
            else [
              ./infrastructure/nix/modules/core/bootloader.nix
              jetpack-nixos.nixosModules.default
              ./infrastructure/nix/hardware/jetson.nix
              ./infrastructure/nix/hardware/px4-interfaces.nix
              ./infrastructure/nix/hardware/cuda-tensorrt.nix
              ./infrastructure/nix/modules/core/rt.nix
              ./infrastructure/nix/modules/security/lockdown.nix
              ./infrastructure/nix/modules/security/tpm-wg.nix
              ./infrastructure/nix/modules/security/tpm2.nix
              {networking.hostName = hostname;}
            ]
          );
      };
  in {
    nixosConfigurations = {
      "dev-drone" = mkDrone {
        hostname = "dev-drone";
        profile = "dev";
        system = "aarch64-linux";
      };
      "sim-drone" = mkDrone {
        hostname = "sim-drone";
        profile = "sim";
        system = "aarch64-linux";
        isSim = true;
      };
      "prod-swarm" = mkDrone {
        hostname = "prod-swarm";
        profile = "prod";
        system = "aarch64-linux";
      };
      "prod-swarm-firmware-signed" = mkDrone {
        hostname = "prod-swarm";
        profile = "prod";
        system = "aarch64-linux";
        signing = true;
      };
    };

    formatter = forAllSystems (system: nixpkgs.legacyPackages.${system}.alejandra);

    checks = forAllSystems (system: let
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      rust-policy =
        pkgs.runCommand "ringil-rust-policy" {
          nativeBuildInputs = [pkgs.cargo pkgs.rustc (rustfmtFor system) pkgs.python3];
        } ''
          cd ${self}
          export CARGO_NET_OFFLINE=true
          python3 -B -m unittest \
            tools.test_architecture.RuntimeBoundary.test_workspace_has_one_release_identity_and_lint_policy \
            tools.test_architecture.RuntimeBoundary.test_rust_policy_covers_public_contracts_and_runtime_hazards
          cargo fmt --all -- --check
          touch "$out"
        '';
    });

    apps =
      (forAllSystems (system: let
        pkgs = nixpkgs.legacyPackages.${system};
        nativeLibraries = with pkgs;
          [openssl]
          ++ lib.optionals stdenv.hostPlatform.isLinux [glib gst_all_1.gstreamer gst_all_1.gst-plugins-base udev v4l-utils];
        test = pkgs.writeShellApplication {
          name = "ringil-test";
          runtimeInputs = with pkgs;
            [cargo rustc (rustfmtFor system) clippy pkg-config protobuf cmake ffmpeg-headless alejandra nix bash ripgrep stdenv.cc llvmPackages_23.llvm (python3.withPackages (ps: [ps.tree-sitter ps.tree-sitter-rust ps.onnx ps.numpy]))]
            ++ lib.optionals stdenv.hostPlatform.isLinux [libclang util-linux]
            ++ nativeLibraries;
          text = ''
            export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-$PWD/target}"
            export PKG_CONFIG_PATH="${pkgs.lib.makeSearchPathOutput "dev" "lib/pkgconfig" nativeLibraries}''${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
            ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isDarwin ''
              export MACOSX_DEPLOYMENT_TARGET="${pkgs.stdenv.hostPlatform.darwinMinVersion}"
              export RUSTFLAGS="-Lnative=${pkgs.libiconv}/lib ''${RUSTFLAGS:-}"
            ''}
            ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              export LIBCLANG_PATH="${pkgs.libclang.lib}/lib"
              export BINDGEN_EXTRA_CLANG_ARGS="-isystem ${pkgs.glibc.dev}/include''${BINDGEN_EXTRA_CLANG_ARGS:+ $BINDGEN_EXTRA_CLANG_ARGS}"
            ''}
            alejandra --check .
            nix-instantiate --eval --strict --expr 'import ./tests/tegra-boot.nix'
            nix-instantiate --eval --strict --expr 'import ./tests/analytics.nix'
            nix-instantiate --eval --strict --expr 'import ./tests/boot-monitor.nix'
            nix-instantiate --eval --strict --expr 'import ./tests/flight-boundary.nix'
            nix-instantiate --eval --strict --expr 'import ./tests/access.nix'
            bash ./tests/tegra-provisioning.sh
            python3 -B -m unittest discover -s tests
            python3 -B -m unittest discover -s tools
            cargo fmt --all -- --check
            export ORT_DYLIB_PATH="${pkgs.onnxruntime}/lib/libonnxruntime${pkgs.stdenv.hostPlatform.extensions.sharedLibrary}"
            mkdir -p "$CARGO_TARGET_DIR"
            MODEL_DIR=$(mktemp -d "$CARGO_TARGET_DIR/onnx.XXXXXXXX")
            unset RINGIL_TEST_YOLO26S
            export MODEL_DIR
            generator="$PWD/tools/onnx_fixtures.py"
            (cd "$MODEL_DIR" && python3 -B "$generator")
            if [[ "''${1:-}" == --distribution ]]; then
              exec cargo test --locked -p ringil-bridge --features onnx-tests --test distribution -- --nocapture
            fi
            cargo clippy --workspace --all-targets --locked --features ringil-bridge/onnx-tests -- -D warnings
            cargo clippy --workspace --all-targets --locked --features ringil-perception/jetson -- -D warnings
            cargo check --workspace --locked --features ringil-perception/jetson
            RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
            cargo test --workspace --locked --features ringil-bridge/onnx-tests
            cargo test --workspace --locked --example sih
            cargo build --workspace --locked --example sih --bin ringil-bridge
            if [[ "''${1:-}" == --coverage ]]; then
              bash tools/coverage.sh
            elif [[ "''${1:-}" == --camera ]]; then
              if [[ $# -ne 2 ]]; then
                echo "usage: --camera VERIFIED_YOLO26S_FILE" >&2
                exit 1
              fi
              MODEL_DIR=$(mktemp -d "$CARGO_TARGET_DIR/verified.XXXXXXXX")
              trap 'rm -f -- "$MODEL_DIR/yolo26s.onnx"; rmdir -- "$MODEL_DIR"' EXIT
              bash models/setup_models.sh "$2" "$MODEL_DIR"
              RINGIL_TEST_YOLO26S=1 cargo test --workspace --locked --features ringil-perception/onnx-tests \
                --test pipeline_tests --config profile.test.package.ringil-perception.opt-level=3 -- --nocapture
            elif [[ "''${1:-}" == --trace-sih ]]; then
              RINGIL_TRACE_SIH=1 cargo test --workspace --locked --test otlp -- --nocapture
            fi
          '';
        };
      in {
        test = {
          type = "app";
          meta.description = "Check Ringil deployment policies and Rust workspace";
          program = "${test}/bin/ringil-test";
        };
      }))
      // {
        x86_64-linux = let
          pkgs = nixpkgs.legacyPackages.x86_64-linux;
          provision = action:
            pkgs.writeShellApplication {
              name = "ringil-jetson-${action}";
              runtimeInputs = with pkgs; [bash coreutils openssl efitools util-linux nix];
              text = ''
                exec ${pkgs.bash}/bin/bash ${./infrastructure/nix/scripts/jetson-provisioning.sh} ${action} "$@"
              '';
            };
        in {
          generate-jetson-keys = {
            type = "app";
            program = "${provision "generate"}/bin/ringil-jetson-generate";
          };
          check-jetson-keys = {
            type = "app";
            program = "${provision "check"}/bin/ringil-jetson-check";
          };
          build-jetson-flash = {
            type = "app";
            program = "${provision "build"}/bin/ringil-jetson-build";
          };
        };
      };

    devShells = forAllSystems (system: let
      pkgs = import nixpkgs {
        inherit system;
        config.allowUnfree = true;
        overlays =
          if system == "aarch64-linux"
          then [nix-ros-overlay.overlays.default]
          else [];
      };
    in {
      default = pkgs.mkShell {
        name = "drone-dev";

        packages = with pkgs;
          [cargo rustc (rustfmtFor system) clippy pkg-config protobuf cmake ffmpeg-headless alejandra]
          ++ lib.optionals stdenv.hostPlatform.isLinux [
            colcon
            rosPackages.lyrical.ros-core
            rosPackages.lyrical.rmw-zenoh-cpp
          ];

        buildInputs = with pkgs;
          [openssl]
          ++ lib.optionals stdenv.hostPlatform.isLinux [glib udev v4l-utils gst_all_1.gstreamer gst_all_1.gst-plugins-base libclang];

        shellHook = ''
          export ORT_DYLIB_PATH="${pkgs.onnxruntime}/lib/libonnxruntime${pkgs.stdenv.hostPlatform.extensions.sharedLibrary}"
          echo "Ringil development environment (${system})"

          ${pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
            export RMW_IMPLEMENTATION=rmw_zenoh_cpp
            export ROS_DOMAIN_ID=42
            echo "ROS 2 is active with RMW: $RMW_IMPLEMENTATION"
          ''}
        '';
      };
    });
  };
}
