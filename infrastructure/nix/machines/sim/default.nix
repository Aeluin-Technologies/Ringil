{
  pkgs,
  lib,
  ...
}: {
  system.stateVersion = "26.05";
  ringil.env.mode = "dev";

  hardware.graphics = {
    enable = true;
  };

  environment.systemPackages = with pkgs; [
    rosPackages.lyrical.ros-gz-sim
  ];

  networking.useDHCP = lib.mkDefault true;
}
