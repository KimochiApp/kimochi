// Links the Visual C++ runtime into the Windows helpers Kimochi ships (scripts/prepare-*.mjs), as
// Tauri does for kimochi.exe. Rust otherwise leaves it to VCRUNTIME140.dll, which a PC without
// Microsoft's Visual C++ Redistributable does not have: the helper then never starts (#514).
// As `--config`, so that it adds to the flags in .cargo/config.toml instead of replacing them.
// It leaves the MinGW builds (macOS, Linux) as they are.
export const STATIC_CRT = [
  '--config',
  `target.'cfg(target_env = "msvc")'.rustflags = ["-C", "target-feature=+crt-static"]`
]
