//! [`PackageLimits`]: the hard limits packages are read under.

/// Hard limits on untrusted packages. The defaults suit emoji-sized assets
/// with generous headroom; anything beyond them is refused, not truncated.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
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
    /// Set the `max_archive_bytes` field.
    #[must_use]
    pub fn max_archive_bytes(mut self, max_archive_bytes: u64) -> Self {
        self.max_archive_bytes = max_archive_bytes;
        self
    }

    /// Set the `max_file_bytes` field.
    #[must_use]
    pub fn max_file_bytes(mut self, max_file_bytes: u64) -> Self {
        self.max_file_bytes = max_file_bytes;
        self
    }

    /// Set the `max_manifest_bytes` field.
    #[must_use]
    pub fn max_manifest_bytes(mut self, max_manifest_bytes: u64) -> Self {
        self.max_manifest_bytes = max_manifest_bytes;
        self
    }

    /// Set the `max_entries` field.
    #[must_use]
    pub fn max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries;
        self
    }

    /// Set the `max_total_bytes` field.
    #[must_use]
    pub fn max_total_bytes(mut self, max_total_bytes: u64) -> Self {
        self.max_total_bytes = max_total_bytes;
        self
    }

    /// Set the `max_dimension` field.
    #[must_use]
    pub fn max_dimension(mut self, max_dimension: u32) -> Self {
        self.max_dimension = max_dimension;
        self
    }

    /// Set the `max_frames` field.
    #[must_use]
    pub fn max_frames(mut self, max_frames: u32) -> Self {
        self.max_frames = max_frames;
        self
    }

    /// Set the `max_decoded_bytes` field.
    #[must_use]
    pub fn max_decoded_bytes(mut self, max_decoded_bytes: u64) -> Self {
        self.max_decoded_bytes = max_decoded_bytes;
        self
    }

    /// Set the `max_packages` field.
    #[must_use]
    pub fn max_packages(mut self, max_packages: usize) -> Self {
        self.max_packages = max_packages;
        self
    }

    /// Set the `max_layer_packages` field.
    #[must_use]
    pub fn max_layer_packages(mut self, max_layer_packages: usize) -> Self {
        self.max_layer_packages = max_layer_packages;
        self
    }

    /// Set the `max_layer_bytes` field.
    #[must_use]
    pub fn max_layer_bytes(mut self, max_layer_bytes: u64) -> Self {
        self.max_layer_bytes = max_layer_bytes;
        self
    }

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
