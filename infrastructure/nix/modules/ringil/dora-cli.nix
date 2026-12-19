{
  lib,
  rustPlatform,
  fetchCrate,
  pkg-config,
  openssl,
  perl,
  protobuf,
  cmake,
}:
rustPlatform.buildRustPackage rec {
  pname = "dora-cli";
  version = "1.2.0";
  src = fetchCrate {
    inherit pname version;
    hash = "sha256-3O+x+TxfC4ysjSx0vKuvuQrSeqb7HBKk/zQSE74xbjU=";
  };

  # Keep evaluation independent of the build platform and prohibit lock drift.
  cargoLock.lockFile = ./dora-cli.lock;
  postPatch = ''
    cmp Cargo.lock ${./dora-cli.lock}
  '';
  nativeBuildInputs = [pkg-config perl protobuf cmake];
  buildInputs = [openssl];
  meta = {
    description = "Dora local dataflow runner";
    homepage = "https://dora-rs.ai";
    license = lib.licenses.asl20;
  };
}
