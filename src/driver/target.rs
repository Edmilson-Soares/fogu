//! What a program is compiled for: this machine, or another one with `--target`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    Linux,
    MacOs,
    Windows,
    /// WebAssembly with WASI preview 1.
    Wasi,
}

#[derive(PartialEq, Eq, Debug)]
pub struct Target {
    /// What the messages and the folders of `build/` say.
    pub name: &'static str,
    /// The names of the downloads are also accepted.
    short: &'static str,
    /// Those of Fogu 0.8; the first one is in the executables of `fogu --compile`.
    others: &'static [&'static str],
    /// For LLVM.
    pub triple: &'static str,
    /// For `zig cc -target`; on Linux, with the oldest glibc that the programs accept.
    pub zig: &'static str,
    /// The cross compiler of GCC, as Debian and Homebrew call it.
    pub gcc: Option<&'static str>,
    pub system: System,
    /// As in `std::env::consts::ARCH`.
    pub arch: &'static str,
    /// With its own C library (musl) inside: it runs on any Linux.
    pub is_static: bool,
    /// The oldest processor, for `zig` and for LLVM. Empty: any of the architecture.
    pub cpu: &'static str,
    pub features: &'static str,
}

pub static TARGETS: [Target; 10] = [
    Target {
        name: "x86_64-unknown-linux-musl",
        short: "linux-x86_64",
        others: &["linux-x64", "linux"],
        triple: "x86_64-unknown-linux-musl",
        zig: "x86_64-linux-musl",
        gcc: Some("x86_64-linux-musl-gcc"),
        system: System::Linux,
        arch: "x86_64",
        is_static: true,
        cpu: "",
        features: "",
    },
    Target {
        name: "aarch64-unknown-linux-musl",
        short: "linux-arm64",
        others: &["linux-arm64", "raspberry", "rpi", "raspberry-arm64"],
        triple: "aarch64-unknown-linux-musl",
        zig: "aarch64-linux-musl",
        gcc: Some("aarch64-linux-musl-gcc"),
        system: System::Linux,
        arch: "aarch64",
        is_static: true,
        cpu: "",
        features: "",
    },
    // 32 bits: a Raspberry Pi 2 or later
    Target {
        name: "armv7-unknown-linux-musleabihf",
        short: "linux-armv7",
        others: &["linux-armv7", "raspberry-armv7", "rpi-armv7", "armv7-unknown-linux-gnueabihf"],
        triple: "armv7-unknown-linux-musleabihf",
        zig: "arm-linux-musleabihf",
        gcc: Some("armv7l-linux-musleabihf-gcc"),
        system: System::Linux,
        arch: "arm",
        is_static: true,
        cpu: "generic+v7a+vfp3d16-neon",
        features: "+v7,+vfp3d16,+thumb2,-neon",
    },
    // the first Raspberry Pi and the Zero, and all the later ones
    Target {
        name: "arm-unknown-linux-musleabihf",
        short: "linux-armv6",
        others: &["linux-armv6"],
        triple: "arm-unknown-linux-musleabihf",
        zig: "arm-linux-musleabihf",
        gcc: Some("armv6-linux-musleabihf-gcc"),
        system: System::Linux,
        arch: "arm",
        is_static: true,
        cpu: "arm1176jzf_s",
        features: "+strict-align,+v6,+vfp2",
    },
    Target {
        name: "x86_64-unknown-linux-gnu",
        short: "linux-x86_64-gnu",
        others: &["linux-x64-gnu"],
        triple: "x86_64-unknown-linux-gnu",
        zig: "x86_64-linux-gnu.2.28",
        gcc: Some("x86_64-linux-gnu-gcc"),
        system: System::Linux,
        arch: "x86_64",
        is_static: false,
        cpu: "",
        features: "",
    },
    Target {
        name: "aarch64-unknown-linux-gnu",
        short: "linux-arm64-gnu",
        others: &["linux-arm64-gnu"],
        triple: "aarch64-unknown-linux-gnu",
        zig: "aarch64-linux-gnu.2.28",
        gcc: Some("aarch64-linux-gnu-gcc"),
        system: System::Linux,
        arch: "aarch64",
        is_static: false,
        cpu: "",
        features: "",
    },
    Target {
        name: "x86_64-apple-darwin",
        short: "macos-x86_64",
        others: &["macos-x64", "mac-x64", "darwin-x64"],
        triple: "x86_64-apple-macosx11.0.0",
        zig: "x86_64-macos",
        gcc: None,
        system: System::MacOs,
        arch: "x86_64",
        is_static: false,
        cpu: "",
        features: "",
    },
    Target {
        name: "aarch64-apple-darwin",
        short: "macos-arm64",
        others: &["macos-arm64", "mac", "macos", "darwin-arm64"],
        triple: "arm64-apple-macosx11.0.0",
        zig: "aarch64-macos",
        gcc: None,
        system: System::MacOs,
        arch: "aarch64",
        is_static: false,
        cpu: "",
        features: "",
    },
    Target {
        name: "x86_64-pc-windows-gnu",
        short: "windows-x86_64",
        others: &["windows-x64", "windows", "win"],
        triple: "x86_64-pc-windows-gnu",
        zig: "x86_64-windows-gnu",
        gcc: Some("x86_64-w64-mingw32-gcc"),
        system: System::Windows,
        arch: "x86_64",
        is_static: false,
        cpu: "",
        features: "",
    },
    // experimental: without tasks, see docs/WASM.md
    Target {
        name: "wasm32-wasip1",
        short: "wasm32-wasi",
        others: &["wasm32-wasi", "wasm", "wasi"],
        triple: "wasm32-unknown-wasip1",
        zig: "wasm32-wasi",
        gcc: None,
        system: System::Wasi,
        arch: "wasm32",
        is_static: false,
        cpu: "",
        features: "",
    },
];

pub fn parse(name: &str) -> Result<&'static Target, String> {
    TARGETS.iter().find(|t| t.name == name || t.short == name || t.others.contains(&name)).ok_or_else(|| {
        let known: Vec<_> = TARGETS.iter().map(|t| format!("\n    {:<30} or {}", t.name, t.platform())).collect();
        format!("unknown target `{name}`; the targets are:{}", known.concat())
    })
}

/// This machine; on Linux, with the C library inside.
pub fn own() -> Option<&'static Target> {
    TARGETS.iter().find(|t| t.system == host() && t.arch == std::env::consts::ARCH && (t.is_static || t.system != System::Linux))
}

impl System {
    /// What the name of an executable ends in.
    pub fn extension(self) -> &'static str {
        match self {
            System::Windows => "exe",
            System::Wasi => "wasm",
            System::Linux | System::MacOs => "",
        }
    }
}

impl Target {
    pub fn is_wasm(&self) -> bool {
        self.system == System::Wasi
    }

    pub fn platform(&self) -> &'static str {
        self.others[0]
    }

    /// The other short names.
    pub fn others(&self) -> Option<String> {
        let all: Vec<_> = std::iter::once(&self.short).chain(&self.others[1..]).filter(|n| **n != self.platform()).copied().collect();
        (!all.is_empty()).then(|| all.join(", "))
    }

    /// Is it this machine? Then nothing changes: the usual C compiler links.
    pub fn is_host(&self) -> bool {
        self.system == host() && self.arch == std::env::consts::ARCH && !self.is_static
    }

    /// The C compiler says of itself, with `-dumpmachine`, what it compiles for.
    pub fn matches(&self, machine: &str) -> bool {
        let arch = match machine.split('-').next() {
            Some("arm64") => "aarch64",
            // each one has a C library for its processors
            Some(arch) if arch.starts_with("armv7") => "armv7",
            Some(arch) if arch.starts_with("armv6") => "armv6",
            Some(arch) => arch,
            None => "",
        };
        let own = self.short.strip_prefix("linux-").filter(|s| s.starts_with("armv")).unwrap_or(self.arch);
        let system = match self.system {
            System::Linux => machine.contains("linux") && machine.contains("musl") == self.is_static && !machine.contains("android"),
            System::MacOs => machine.contains("darwin") || machine.contains("macos"),
            System::Windows => machine.contains("mingw") || machine.contains("windows-gnu"),
            System::Wasi => machine.contains("wasi") && !machine.contains("threads"),
        };
        arch == own && system
    }
}

pub fn host() -> System {
    if cfg!(windows) {
        System::Windows
    } else if cfg!(target_os = "macos") {
        System::MacOs
    } else {
        System::Linux
    }
}

/// As in `TARGETS`.
pub fn host_name() -> &'static str {
    TARGETS.iter().find(|t| t.is_host()).map_or("", |t| t.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for t in &TARGETS {
            assert_eq!(parse(t.name), Ok(t));
            assert_eq!(parse(t.short), Ok(t));
            assert!(t.others.iter().all(|n| parse(n) == Ok(t)), "{}", t.name);
        }
        assert!(parse("sparc").unwrap_err().contains("x86_64-unknown-linux-gnu"));
        assert_eq!(TARGETS.iter().filter(|t| t.is_host()).count(), 1);
        assert_eq!(own().map(|t| t.arch), Some(std::env::consts::ARCH));
    }

    #[test]
    fn compilers() {
        let only = |machine: &str| TARGETS.iter().filter(|t| t.matches(machine)).map(|t| t.name).collect::<Vec<_>>();
        assert_eq!(only("x86_64-alpine-linux-musl"), ["x86_64-unknown-linux-musl"]);
        assert_eq!(only("x86_64-linux-gnu"), ["x86_64-unknown-linux-gnu"]);
        assert_eq!(only("aarch64-unknown-linux-gnu"), ["aarch64-unknown-linux-gnu"]);
        assert_eq!(only("arm64-apple-darwin25.6.0"), ["aarch64-apple-darwin"]);
        assert_eq!(only("x86_64-w64-mingw32"), ["x86_64-pc-windows-gnu"]);
        assert_eq!(only("armv7l-linux-musleabihf"), ["armv7-unknown-linux-musleabihf"]);
        assert_eq!(only("armv6-linux-musleabihf"), ["arm-unknown-linux-musleabihf"]);
        assert_eq!(only("wasm32-unknown-wasi"), ["wasm32-wasip1"]);
        for other in ["arm-linux-gnueabihf", "i686-w64-mingw32", "x86_64-pc-cygwin", ""] {
            assert!(only(other).is_empty(), "{other}");
        }
    }
}
