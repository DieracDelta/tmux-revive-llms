{ self, system, codex-nix, claude-code-nix }:
{ pkgs, modulesPath, ... }:
{
  imports = [ "${modulesPath}/virtualisation/qemu-vm.nix" ];

  networking.hostName = "tmux-revive-vm";
  system.stateVersion = "26.05";
  networking.useDHCP = true;
  networking.firewall.enable = false;
  nix.settings.experimental-features = [ "nix-command" "flakes" ];

  services.openssh = {
    enable = true;
    settings = {
      PermitRootLogin = "yes";
      PasswordAuthentication = true;
    };
  };

  users.users.root.initialPassword = "root";
  services.getty.autologinUser = "root";

  environment.systemPackages = with pkgs; [
    tmux
    fish
    bash
    coreutils
    gnugrep
    gawk
    jq
    procps
    openssh
    codex-nix.packages.${system}.codex
    claude-code-nix.packages.${system}.claude-code
    self.packages.${system}.tmux-revive
  ];

  virtualisation = {
    graphics = false;
    memorySize = 1536;
    cores = 2;
    diskSize = 61440;
  };
}
