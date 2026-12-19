let
  dev = import ../infrastructure/nix/profiles/dev.nix;
  machine = import ../infrastructure/nix/machines/dev/default.nix {};
  sim = import ../infrastructure/nix/machines/sim/default.nix {
    pkgs = {};
    lib = {};
  };
in
  assert !(dev ? users.users.root.hashedPassword);
  assert !(sim ? users.users.root.initialPassword);
  assert !(machine ? services.openssh.settings.PermitRootLogin);
  assert dev.services.openssh.settings.PermitRootLogin == "no";
  assert !dev.services.openssh.settings.PasswordAuthentication; true
