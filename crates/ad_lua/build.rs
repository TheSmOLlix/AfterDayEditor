//! With the feature `aot`, builds the C made of a project's scripts by `tools/aot/generate.py`.

fn main() {
    println!("cargo::rerun-if-env-changed=LUAOT_GEN");
    println!("cargo::rerun-if-env-changed=LUAOT_DIR");
    #[cfg(feature = "aot")]
    {
        let need = |name: &str| {
            std::path::PathBuf::from(std::env::var(name).unwrap_or_else(|_| {
                panic!("the feature `aot` needs {name}; see tools/aot/generate.py")
            }))
        };
        let generated = need("LUAOT_GEN");
        println!("cargo::rerun-if-changed={}", generated.display());
        let mut build = cc::Build::new();
        build
            .include(need("LUAOT_DIR").join("src"))
            .include(&generated)
            .opt_level(2)
            .warnings(false);
        for entry in std::fs::read_dir(&generated).expect("LUAOT_GEN") {
            let path = entry.expect("LUAOT_GEN").path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            // The footer is a part of the others.
            if name.ends_with(".c") && name != "luaot_footer.c" {
                build.file(path);
            }
        }
        build.compile("luaot_scripts");
    }
}
