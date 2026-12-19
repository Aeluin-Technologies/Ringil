{
  lib,
  config,
  pkgs,
  ...
}: let
  isProd = config.ringil.env.mode == "prod";
in {
  users.mutableUsers = !isProd;
  users.allowNoPasswordLogin = isProd;

  users.users.root = {
    hashedPassword = lib.mkIf isProd "!";
    shell = lib.mkIf isProd "${pkgs.shadow}/bin/nologin";
  };

  security.sudo.enable = lib.mkDefault (!isProd);
}
