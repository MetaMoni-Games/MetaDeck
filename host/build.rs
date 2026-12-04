use embed_manifest::manifest::AssemblyIdentity;
use embed_manifest::{embed_manifest, empty_manifest};

const COMMON_CONTROLS: &str = "Microsoft.Windows.Common-Controls";
const COMMON_CONTROLS_VERSION: [u16; 4] = [6, 0, 0, 0];
const COMMON_CONTROLS_PUBLIC_KEY_TOKEN: u64 = 0x6595_b641_44cc_f1df;

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let manifest = empty_manifest().dependency(AssemblyIdentity::new(
            COMMON_CONTROLS,
            COMMON_CONTROLS_VERSION,
            COMMON_CONTROLS_PUBLIC_KEY_TOKEN,
        ));
        embed_manifest(manifest).expect("the host manifest is embedded");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
