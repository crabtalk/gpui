//! Textures another device produced, copied into a window's sprite atlas.

use std::os::windows::io::BorrowedHandle;

/// The adapter a window's atlas renders on, as its locally unique identifier.
/// A producer creates its shared textures on this adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgiAdapterId {
    /// The identifier's low part.
    pub low: u32,
    /// The identifier's high part.
    pub high: i32,
}

/// A single-plane BGRA8 texture with one mip level and one sample, in D3D12
/// `COMMON` state, produced on the atlas's adapter.
///
/// Both NT handles must stay valid until the update that names them returns.
/// The producer signals `fence` with `value` after writing the texture, and
/// does not write it again until that update's completion runs. Keyed-mutex
/// resources are unsupported.
pub struct SharedTexture<'a> {
    /// The texture's shared NT handle.
    pub resource: BorrowedHandle<'a>,
    /// The shared fence the producer signals.
    pub fence: BorrowedHandle<'a>,
    /// The value the producer signals once the texture is written.
    pub value: u64,
}
