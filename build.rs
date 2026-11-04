use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn find_resource_compiler(manifest_dir: &Path, architecture: &str) -> PathBuf {
    if let Some(path) = env::var_os("RC").map(PathBuf::from) {
        if path.is_file() {
            return path;
        }
    }

    if let Ok(output) = Command::new("where.exe").arg("rc.exe").output() {
        if output.status.success() {
            if let Some(path) = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .map(PathBuf::from)
                .find(|path| path.is_file())
            {
                return path;
            }
        }
    }

    if let Some(sdk_dir) = env::var_os("WindowsSdkDir").map(PathBuf::from) {
        let bin = sdk_dir.join("bin");
        if let Some(version) = env::var_os("WindowsSDKVersion") {
            let path = bin.join(version).join(architecture).join("rc.exe");
            if path.is_file() {
                return path;
            }
        }
        if let Ok(entries) = fs::read_dir(bin) {
            let mut versions: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
            versions.sort();
            for version in versions.into_iter().rev() {
                let path = version.join(architecture).join("rc.exe");
                if path.is_file() {
                    return path;
                }
            }
        }
    }

    let program_files = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let sdk_bin = program_files.join(r"Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(sdk_bin) {
        let mut versions: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        versions.sort();
        for version in versions.into_iter().rev() {
            let path = version.join(architecture).join("rc.exe");
            if path.is_file() {
                return path;
            }
        }
    }

    panic!(
        "Windows Resource Compiler (rc.exe) was not found. Install the Windows SDK or set RC. Project: {}",
        manifest_dir.display()
    );
}

fn main() {
    println!("cargo:rerun-if-changed=installer/rustxmind.rc");
    println!("cargo:rerun-if-changed=installer/RustXmind.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");

    let target = env::var("TARGET").unwrap_or_default();
    if !target.ends_with("-windows-msvc") {
        return;
    }

    let architecture = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => panic!("Unsupported Windows target architecture: {target}"),
    };
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let installer_dir = manifest_dir.join("installer");
    let resource_compiler = find_resource_compiler(&manifest_dir, architecture);
    let resource_file = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("rustxmind.res");
    let output = Command::new(&resource_compiler)
        .current_dir(&installer_dir)
        .arg("/nologo")
        .arg(format!("/fo{}", resource_file.display()))
        .arg("rustxmind.rc")
        .output()
        .unwrap_or_else(|error| {
            panic!(
                "Could not run {}: {error}",
                resource_compiler.display()
            )
        });
    if !output.status.success() {
        panic!(
            "rc.exe failed: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    println!(
        "cargo:rustc-link-arg-bin=rust-xmind={}",
        resource_file.display()
    );
}
