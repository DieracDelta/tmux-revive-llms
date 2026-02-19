{
  description = "tmux-revive-llms: Rust replacement for tmux-resurrect + tmux-continuum";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay.url = "github:oxalica/rust-overlay";
    codex-nix.url = "github:sadjow/codex-nix";
    claude-code-nix.url = "github:sadjow/claude-code-nix";
  };

  outputs = { self, nixpkgs, rust-overlay, codex-nix, claude-code-nix, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;

      mkPkgs = system:
        import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };

      mkPackage = system:
        let
          pkgs = mkPkgs system;
          rustToolchain = pkgs.rust-bin.stable.latest.default;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };
        in
        rustPlatform.buildRustPackage {
          pname = "tmux-revive";
          version = "0.1.0";

          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;

          nativeBuildInputs = [ pkgs.pkg-config ];

          meta = with pkgs.lib; {
            description = "Rust replacement for tmux-resurrect + tmux-continuum with LLM resume";
            license = licenses.mit;
            platforms = platforms.unix;
            mainProgram = "tmux-revive";
          };
        };
    in
    {
      overlays.default = final: _prev: {
        tmux-revive-llms = self.packages.${final.system}.default;
      };

      packages = forAllSystems (system:
        let
          pkgs = mkPkgs system;
        in
        {
          default = mkPackage system;
          tmux-revive = mkPackage system;
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
          dev-vm =
            let
              vmDrv = import ./nix/dev-vm.nix {
                inherit self nixpkgs system codex-nix claude-code-nix;
              };
            in
            pkgs.writeShellScriptBin "dev-vm" ''
              set -euo pipefail
              shopt -s nullglob
              runners=(${vmDrv}/bin/run-*-vm)
              if [ "''${#runners[@]}" -eq 0 ]; then
                echo "tmux-revive: no VM runner found under ${vmDrv}/bin" >&2
                ls -la ${vmDrv}/bin >&2 || true
                exit 1
              fi
              exec "''${runners[0]}" "$@"
            '';
        });

      apps = forAllSystems (system:
        let
          pkgs = mkPkgs system;
        in
        pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
          dev-vm = {
            type = "app";
            program = "${self.packages.${system}.dev-vm}/bin/dev-vm";
          };
        });

      devShells = forAllSystems (system:
        let
          pkgs = mkPkgs system;
          rustToolchain = pkgs.rust-bin.stable.latest.default;
        in
        {
          default = pkgs.mkShell {
            packages = [
              rustToolchain
              pkgs.rust-analyzer
              pkgs.clippy
              pkgs.rustfmt
              pkgs.pkg-config
              pkgs.tmux
            ];
          };
        });
    }
    // {
      checks = forAllSystems (system:
        let
          pkgs = mkPkgs system;
          base = {
            default = self.packages.${system}.default;
          };
        in
        base
        // pkgs.lib.optionalAttrs pkgs.stdenv.isLinux {
          vm-save-restore-llm = import ./nix/tests/vm-save-restore-llm.nix {
            inherit pkgs self nixpkgs system codex-nix claude-code-nix;
          };
        });
    };
}
