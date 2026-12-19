{pkgs, ...}:
pkgs.rustPlatform.buildRustPackage {
  pname = "ringil-workspace";
  version = "0.1.0";
  src = ../../../..;
  cargoLock = {
    lockFile = ../../../../Cargo.lock;
    outputHashes = {
      "galadril-ontology-0.1.0" = "sha256-B+A3+KviZCuqzs3ABOKgieR7286Htgn6J+XzLL4hAFc=";
      "passerelle-0.1.0" = "sha256-t0N5iq6pwbloYpaWA4QUeq5ABu8WoiuOyyZWfSq/MgE=";
    };
  };
  buildFeatures = ["ringil-perception/jetson"];
  nativeBuildInputs = with pkgs; [pkg-config protobuf cmake rustPlatform.bindgenHook];
  buildInputs = with pkgs; [openssl ffmpeg];
}
