use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Locates an executable on `PATH` without relying on the shell.
fn which(program: &str) -> Option<PathBuf> {
    let output = Command::new("where.exe").arg(program).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

fn find_resource_compiler(architecture: &str) -> PathBuf {
    if let Some(path) = env::var_os("RC").map(PathBuf::from) {
        if path.is_file() {
            return path;
        }
    }

    if let Some(path) = which("rc.exe") {
        return path;
    }

    if let Some(sdk_dir) = env::var_os("WindowsSdkDir").map(PathBuf::from) {
        let bin = sdk_dir.join("bin");
        let versioned = env::var_os("WindowsSDKVersion")
            .map(PathBuf::from)
            .map(|version| bin.join(version).join(architecture).join("rc.exe"))
            .filter(|path| path.is_file());
        if let Some(path) = versioned {
            return path;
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
        "Windows Resource Compiler (rc.exe) was not found. Install the Windows SDK or set RC, \
         or build with the -windows-gnu toolchain, which uses windres instead."
    );
}

fn find_windres() -> PathBuf {
    if let Some(path) = env::var_os("WINDRES").map(PathBuf::from) {
        if path.is_file() {
            return path;
        }
    }

    if let Some(path) = which("windres.exe") {
        return path;
    }

    panic!(
        "windres.exe was not found. The -windows-gnu target needs it to embed the application \
         icon and version resource. Install mingw-w64 and put its bin directory on PATH, or set \
         WINDRES to the full path of windres.exe."
    );
}

/// windres refuses to guess the machine type, so name it explicitly.
fn windres_target(architecture: &str) -> &'static str {
    match architecture {
        "x64" => "pe-x86-64",
        "x86" => "pe-i386",
        "arm64" => "pe-aarch64",
        other => panic!("windres has no target for architecture {other}"),
    }
}

fn run(mut command: Command, program: &Path) {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("Could not run {}: {error}", program.display()));
    if !output.status.success() {
        panic!(
            "{} failed: {}{}",
            program.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn main() {
    println!("cargo:rerun-if-changed=installer/rustxmind.rc");
    println!("cargo:rerun-if-changed=installer/RustXmind.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");

    let target = env::var("TARGET").unwrap_or_default();
    let msvc = target.ends_with("-windows-msvc");
    let gnu = target.ends_with("-windows-gnu");
    if !msvc && !gnu {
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
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    // MSVC links a compiled `.res` straight away; GNU targets cannot read that format, so
    // windres produces a COFF object carrying the `.rsrc` section instead. Both end up on the
    // link line — returning early on GNU targets is what silently shipped an icon-less exe.
    let resource_object = if msvc {
        let resource_file = out_dir.join("rustxmind.res");
        let compiler = find_resource_compiler(architecture);
        let mut command = Command::new(&compiler);
        command
            .current_dir(&installer_dir)
            .arg("/nologo")
            .arg(format!("/fo{}", resource_file.display()))
            .arg("rustxmind.rc");
        run(command, &compiler);
        resource_file
    } else {
        let resource_file = out_dir.join("rustxmind-rsrc.o");
        let compiler = find_windres();
        let mut command = Command::new(&compiler);
        command
            .current_dir(&installer_dir)
            .args(["-i", "rustxmind.rc", "-O", "coff"])
            .arg(format!("-F{}", windres_target(architecture)))
            .arg("-o")
            .arg(&resource_file);
        run(command, &compiler);
        resource_file
    };

    println!(
        "cargo:rustc-link-arg-bin=rust-xmind={}",
        resource_object.display()
    );
}
