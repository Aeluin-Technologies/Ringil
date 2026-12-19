{
  config,
  lib,
  galadrilConfig,
  ...
}: let
  enabled = galadrilConfig.publicKey != "";
in {
  networking.wireguard.interfaces = lib.mkIf enabled {
    wg-galadril = {
      ips = ["10.100.0.10/24"];
      privateKeyFile = "/run/wireguard/private.key";

      preSetup = ''
        test -s /run/wireguard/private.key || exit 1
      '';

      peers = [
        {
          publicKey = galadrilConfig.publicKey;
          allowedIPs = ["10.100.0.0/16"];
          endpoint = galadrilConfig.endpoint;
          persistentKeepalive = 25;
        }
      ];
    };
  };

  systemd.services."wireguard-wg-galadril" = lib.mkIf enabled {
    after = ["unlock-wg-key.service"];
    requires = ["unlock-wg-key.service"];
  };
}
