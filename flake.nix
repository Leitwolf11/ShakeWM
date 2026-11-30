# SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
# SPDX-License-Identifier: BSD-2-Clause OR ISC

{
  description = "ShakeWM - A fast, scriptable X11 window manager written in Rust";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachSystem [ "x86_64-linux" "aarch64-linux" ] (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
      in
      {
        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "shakewm";
          version = "0.4.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = with pkgs; [ pkg-config ];
          buildInputs = with pkgs; [
            libxkbcommon
            xorg.libxcb
          ];

          meta = with pkgs.lib; {
            description = "A fast, scriptable X11 window manager written in Rust";
            homepage = "https://github.com/Leitwolf11/ShakeWM";
            license = with licenses; [ bsd2 isc ];
            platforms = [ "x86_64-linux" "aarch64-linux" ];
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
}
