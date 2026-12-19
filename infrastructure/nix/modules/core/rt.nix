{
  lib,
  pkgs,
  ...
}: {
  boot.kernelPackages = lib.mkDefault pkgs.nvidia-jetpack.rtkernelPackages;

  boot.kernelParams = [
    "preempt=full"
    "threadirqs"
    "cpufreq.default_governor=performance"
  ];

  powerManagement.cpuFreqGovernor = "performance";
}
