{lib, ...}: {
  options.ringil.env.mode = lib.mkOption {
    type = lib.types.enum ["dev" "prod"];
    default = "prod";
    description = ''
      Production uses a bounded volatile journal and manual analytics startup.
      Development and simulation enable local analytics at boot.
    '';
  };

  options.ringil.tegra.signing.enable = lib.mkEnableOption "host-side Tegra firmware signing";
}
