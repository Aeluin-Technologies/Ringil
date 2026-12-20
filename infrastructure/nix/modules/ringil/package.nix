{pkgs, ...}:
pkgs.rustPlatform.buildRustPackage {
  pname = "ringil-workspace";
  version = "0.1.0";
  src = ../../../..;
  cargoLock = {
    lockFile = ../../../../Cargo.lock;
    outputHashes = {
      "galadril-ontology-0.1.0" = "sha256-SZcJfwo/XuOjcUpzJvqlzhuVZBGrZFHS1lC8Q9n3yD0=";
      "passerelle-0.1.0" = "sha256-t0N5iq6pwbloYpaWA4QUeq5ABu8WoiuOyyZWfSq/MgE=";
    };
  };
  buildFeatures = ["ringil-perception/jetson"];
  nativeBuildInputs = with pkgs; [pkg-config protobuf cmake rustPlatform.bindgenHook];
  buildInputs = with pkgs; [openssl];
}
