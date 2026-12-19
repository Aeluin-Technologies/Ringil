{...}: {
  system.stateVersion = "26.05";

  imports = [
    ../../profiles/prod.nix
    ../../modules/security/anssi-kernel.nix
  ];
}
