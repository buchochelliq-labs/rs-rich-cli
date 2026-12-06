//! [`PackageLimits`]: the hard limits packages are read under.

/// Hard limits on untrusted packages. The defaults suit emoji-sized assets
/// with generous headroom; anything beyond them is refused, not truncated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageLimits {
    /// An archive's size on disk.
    pub max_archive_bytes: u64,
    /// Any one file, uncompressed.
    pub max_file_bytes: u64,
    /// `manifest.json` and `pack.json`.
    pub max_manifest_bytes: u64,
    /// Entries in one archive.
    pub max_entries: usize,
    /// Bytes read, uncompressed, from one archive or one directory (a
    /// package's or a pack's) in total.
    pub max_total_bytes: u64,
    /// Width or height of any image, in pixels.
    pub max_dimension: u32,
    /// Frames in one asset: its animation's plus its frame sequence's.
    pub max_frames: u32,
    /// What one asset takes decoded (RGBA, every frame at canvas size).
    pub max_decoded_bytes: u64,
    /// Packages in one pack.
    pub max_packages: usize,
    /// Packages and packs read from one layer directory (and, for the user
    /// layer, the installed packs after it).
    pub max_layer_packages: usize,
    /// Bytes read, uncompressed, by every package loaded into one layer.
    pub max_layer_bytes: u64,
}

impl PackageLimits {
    /// The package profile of rs-rich-art's
    /// [`DecodeLimits`](rich_art::decode::DecodeLimits): what drawing (the
    /// image cache, intuiTUIve's sprites, the disk cache) decodes a package
    /// image under. It allows no more than loading did: `max_dimension`²
    /// pixels, `max_decoded_bytes` and `max_frames`.
    ///
    /// ```
    /// use rich_micro::PackageLimits;
    ///
    /// let decode = PackageLimits::default().decode_limits();
    /// assert_eq!(decode.max_pixels, 256 * 256);
    /// assert_eq!(decode.max_bytes, 32 << 20);
    /// assert_eq!(decode.max_frames, 240);
    /// ```
    pub fn decode_limits(&self) -> rich_art::decode::DecodeLimits {
        rich_art::decode::DecodeLimits::default()
            .max_pixels(u64::from(self.max_dimension).pow(2))
            .max_bytes(self.max_decoded_bytes)
            .max_frames(self.max_frames as usize)
    }
}

impl Default for PackageLimits {
    fn default() -> Self {
        PackageLimits {
            max_archive_bytes: 8 << 20,
            max_file_bytes: 2 << 20,
            max_manifest_bytes: 64 << 10,
            max_entries: 4096,
            max_total_bytes: 16 << 20,
            max_dimension: 256,
            max_frames: 240,
            max_decoded_bytes: 32 << 20,
            max_packages: 1024,
            max_layer_packages: 4096,
            max_layer_bytes: 256 << 20,
        }
    }
}
