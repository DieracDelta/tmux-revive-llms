{ self, nixpkgs, system, codex-nix, claude-code-nix }:
let
  nixos = nixpkgs.lib.nixosSystem {
    inherit system;
    modules = [
      (import ./common-vm-module.nix { inherit self system codex-nix claude-code-nix; })
      ({ ... }: {
        virtualisation.forwardPorts = [
          {
            from = "host";
            host.port = 2222;
            guest.port = 22;
          }
        ];
      })
    ];
  };
in
nixos.config.system.build.vm
