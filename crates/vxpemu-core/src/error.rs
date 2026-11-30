//! Error type shared by the package loader and the machine.

/// Errors raised while loading or executing a `.vxp`/`.axf` package.
#[derive(Debug, thiserror::Error)]
pub enum VxpError {
    /// The package does not even contain the smallest supported header.
    #[error("package is too small to contain a valid header ({0} bytes)")]
    TooSmall(usize),

    /// Neither a regular, compressed, ELF, nor legacy `.axf` layout.
    #[error("unsupported package format (leading bytes {0:#04x} {1:#04x})")]
    UnsupportedFormat(u8, u8),

    /// A zlib-compressed package failed to inflate.
    #[error("zlib decompression failed: {0}")]
    Inflate(#[from] std::io::Error),

    /// A compressed package section failed to inflate.
    #[error("compressed {0} section inflate failed: {1}")]
    InflateSection(&'static str, std::io::Error),

    /// The package claims a screen size outside the supported range.
    #[error("unsupported screen resolution {0}x{1}")]
    UnsupportedResolution(u16, u16),

    /// The tag block walk ran out of bounds or hit a corrupt record.
    #[error("malformed tag block: {0}")]
    MalformedTagBlock(&'static str),

    /// A guest access landed outside the RAM image.
    #[error("memory fault: {kind} {size} bytes at {addr:#010x}")]
    MemoryFault {
        addr: u32,
        size: usize,
        kind: &'static str,
    },

    /// A guest operation is not implemented by the emulator yet.
    #[error("not implemented: {0}")]
    NotImplemented(&'static str),

    /// A save-state snapshot could not be encoded or decoded.
    #[error("save state: {0}")]
    SaveState(String),

    /// The ELF dynamic table is truncated or internally inconsistent.
    #[error("malformed ELF dynamic table: {0}")]
    MalformedDynamicTable(&'static str),

    /// An ARM relocation type that the loader cannot apply safely.
    #[error("unsupported ARM relocation type {0} at {1:#010x}")]
    UnsupportedRelocation(u32, u32),

    /// A dynamically imported symbol with no emulator-side implementation.
    #[error("unsupported dynamic symbol: {0}")]
    UnsupportedDynamicSymbol(String),
}
