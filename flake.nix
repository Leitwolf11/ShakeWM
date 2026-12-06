# SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
# SPDX-License-Identifier: BSD-2-Clause OR ISC

{
  description = "ShakeWM - A fast, scriptable X11 window manager written in Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" ];
      perSystem = flake-utils.lib.eachSystem supportedSystems (system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
        in
        {
          packages.default = pkgs.rustPlatform.buildRustPackage {
            pname = "shakewm";
            version = "0.5.0";
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;

            nativeBuildInputs = with pkgs; [
              pkg-config
              installShellFiles
            ];
            buildInputs = with pkgs; [
              libxkbcommon
              xorg.libxcb
            ];

            postInstall = ''
              installShellCompletion --cmd shakectl \
                --bash <($out/bin/shakectl completions bash) \
                --fish <($out/bin/shakectl completions fish) \
                --zsh <($out/bin/shakectl completions zsh)
              install -Dm644 <($out/bin/shakectl completions nushell) \
                $out/share/nushell/vendor/autoload/shakectl.nu
            '';

            meta = with pkgs.lib; {
              description = "A fast, scriptable X11 window manager written in Rust";
              homepage = "https://github.com/Leitwolf11/ShakeWM";
              license = with licenses; [ bsd2 isc ];
              platforms = supportedSystems;
              mainProgram = "shakewm";
            };
          };

          packages.shakewm = self.packages.${system}.default;

          devShells.default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.default ];
            nativeBuildInputs = with pkgs; [
              cargo
              rustc
              clippy
              rustfmt
              git-town
              xorg.xorgserver
            ];
          };
        }
      );
    in
    perSystem // {
      nixosModules.default = self.nixosModules.shakewm;
      nixosModules.shakewm = { config, lib, pkgs, ... }:
        let
          cfg = config.services.xserver.windowManager.shakewm;
        in
        {
          options.services.xserver.windowManager.shakewm = {
            enable = lib.mkEnableOption "ShakeWM X11 window manager";
            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.shakewm;
              description = "The ShakeWM package providing `shakewm` and `shakectl`.";
            };
          };

          config = lib.mkIf cfg.enable {
            environment.systemPackages = [ cfg.package ];
            services.xserver.windowManager.session = lib.singleton {
              name = "shakewm";
              start = ''
                ${cfg.package}/bin/shakewm &
                waitPID=$!
              '';
            };
          };
        };
    };
}
