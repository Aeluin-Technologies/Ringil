{
  lib,
  config,
  pkgs,
  ...
}: let
  isProd = config.ringil.env.mode == "prod";
in {
  boot.kernelParams = lib.mkIf isProd [
    "lockdown=confidentiality"
    "page_alloc.shuffle=1"
    "page_poison=1"
    "slab_nomerge"
    "slub_debug=FZP"
    # "init_on_free=1"
  ];

  boot.kernel.sysctl."kernel.yama.ptrace_scope" = lib.mkDefault 1;

  systemd.timers.check-boot = lib.mkIf isProd {
    wantedBy = ["timers.target"];
    timerConfig = {
      OnBootSec = "30s";
      OnUnitActiveSec = "30s";
      AccuracySec = "1s";
    };
  };

  systemd.services.check-boot = lib.mkIf isProd {
    description = "Verify the production EFI mount without modifying it";
    unitConfig.OnFailure = "isolate-analytics.service";
    serviceConfig = {
      Type = "oneshot";
      User = "nobody";
      NoNewPrivileges = true;
      CapabilityBoundingSet = "";
      ExecStart = "${pkgs.util-linux}/bin/findmnt --kernel --noheadings --mountpoint /boot --options ro --output TARGET";
    };
  };

  systemd.services.isolate-analytics = lib.mkIf isProd {
    description = "Stop analytics after EFI mount policy failure";
    serviceConfig = {
      Type = "oneshot";
      NoNewPrivileges = true;
      ExecStart = "/run/current-system/sw/bin/systemctl stop ringil.service";
    };
  };
}
