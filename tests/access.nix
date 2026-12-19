let
  dev = import ../infrastructure/nix/profiles/dev.nix;
  machine = import ../infrastructure/nix/machines/dev/default.nix {};
  sim = import ../infrastructure/nix/machines/sim/default.nix {
    pkgs = {};
    lib = {};
  };
  prod = import ../infrastructure/nix/machines/prod/default.nix {};
  users = import ../infrastructure/nix/modules/security/users.nix {
    lib = {};
    config = {};
    pkgs = {};
  };
  tpm = import ../infrastructure/nix/modules/security/tpm2.nix {pkgs = {};};
  rt = import ../infrastructure/nix/modules/core/rt.nix {
    lib = {};
    config = {};
    pkgs = {};
  };
in
  assert !(users.users.users ? ringil);
  assert !(users ? users.groups.ringil);
  assert !(tpm ? users.users.ringil);
  assert !(rt ? security.pam.loginLimits);
  assert !(prod ? systemd.services.ringil.environment.SWARM_ID);
  assert !(prod ? systemd.services.ringil.environment.NODE_ID);
  assert !(dev ? users.users.root.hashedPassword);
  assert !(sim ? users.users.root.initialPassword);
  assert !(machine ? services.openssh.settings.PermitRootLogin);
  assert dev.services.openssh.settings.PermitRootLogin == "no";
  assert !dev.services.openssh.settings.PasswordAuthentication; true
