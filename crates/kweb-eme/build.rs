// The host of a Content Decryption Module (Widevine's): cdm/host.cpp, against Chromium's header.
fn main() {
    println!("cargo:rerun-if-changed=cdm/host.cpp");
    println!("cargo:rerun-if-changed=cdm/content_decryption_module.h");
    cc::Build::new().cpp(true).std("c++17").file("cdm/host.cpp").include("cdm").warnings(true).compile("kwebcdmhost");
}
