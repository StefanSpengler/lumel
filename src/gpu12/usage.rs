//! How each pass uses each resource, said in Lumel's own words, not a
//! graphics API's: a pass lists what it reads and writes ([`Access`]) and
//! the backend turns the list into its barriers (`states.rs` maps a [`Use`]
//! to a Direct3D 12 resource state; a Vulkan backend would map the same
//! list to image layouts, access masks and stages). Nothing here names a
//! Direct3D type, so another backend can take the declarations as they are.
//!
//! There is no render graph: passes run in the order the frame code calls
//! them, and each says what it needs right before it records. The backend
//! batches the transitions of one declaration into one barrier call.

/// What a pass does with a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Read by shaders (any stage): textures, typed buffers.
    ShaderRead,
    /// Read only by pixel shaders: a target a later pass samples. Saying so
    /// lets the card keep it compressed (a read by any stage may unpack it).
    PixelRead,
    /// Drawn into as a color target.
    ColorTarget,
    /// Depth tested and written.
    DepthWrite,
    /// Depth tested without writing, and may be sampled by pixel shaders at the
    /// same time (compute reads it as [`Use::ShaderRead`]).
    DepthRead,
    /// Read and written by compute shaders, in any order between dispatches.
    Storage,
    CopySource,
    CopyTarget,
    /// Handed to the window (the swap chain's buffer after the frame).
    Present,
    /// A ray tracing acceleration structure (built, then traced).
    AccelStructure,
    /// Read as vertices (the card culling's packed object numbers).
    Vertices,
    /// Read as indirect draw arguments.
    Indirect,
}

/// A resource the renderer made, by its index in the backend's table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceId(pub u32);

/// One resource a pass touches and how.
pub type Access = (ResourceId, Use);

/// The frame's passes and what each declares, in frame order. Read by the
/// frame code and by tests; a pass's list here is the one it hands the backend.
pub mod passes {
    /// The targets a pass draws into or reads, by role; the backend resolves a role to its resource.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Target {
        /// The sun's zones (a depth array).
        SunMaps,
        /// The spot shadow tiles (a depth array).
        SpotMaps,
        /// The scene's depth.
        Depth,
        /// The sun's share per pixel (R8).
        Mask,
        /// The light before the tone map (RGBA16F).
        Light,
        /// The 8-bit colors the tone map or a debug view writes.
        Colors,
        /// Auto exposure's bins and each view's ev.
        Meter,
        /// Where finished frames go.
        Output,
        /// Ambient occlusion before its blur (R8).
        AoRaw,
        /// Ambient occlusion, or the `ao` / `contact` view's picture (R8).
        Ao,
    }

    use super::Use::{self, *};
    use Target::*;

    pub const SUN_ZONES: &[(Target, Use)] = &[(SunMaps, DepthWrite)];
    pub const SPOT_TILES: &[(Target, Use)] = &[(SpotMaps, DepthWrite)];
    pub const PREPASS: &[(Target, Use)] = &[(Depth, DepthWrite)];
    /// The fog's light volume: reads the sun's zones and the spot tiles (its own buffers keep their states).
    pub const FOG: &[(Target, Use)] = &[(SunMaps, ShaderRead), (SpotMaps, ShaderRead)];
    pub const SHADOW_MASK: &[(Target, Use)] = &[(Depth, DepthRead), (SunMaps, ShaderRead), (Mask, ColorTarget)];
    /// The ray traced sun shadow: reads the prepass's depth (compute), writes the mask.
    pub const RAY_MASK: &[(Target, Use)] = &[(Depth, ShaderRead), (Mask, Storage)];
    /// Ambient occlusion and contact shadows from the prepass's depth (`gpu::ao`): the raw
    /// occlusion, its blur, contact multiplied into the mask, or into the views' picture.
    pub const SCREEN_AO: &[(Target, Use)] = &[(Depth, DepthRead), (AoRaw, ColorTarget)];
    pub const SCREEN_BLUR: &[(Target, Use)] = &[(Depth, DepthRead), (AoRaw, PixelRead), (Ao, ColorTarget)];
    /// Which surfaces cast shadows, into the raw occlusion's picture (contact shadows skip the rest).
    pub const SCREEN_CASTERS: &[(Target, Use)] = &[(Depth, DepthRead), (AoRaw, ColorTarget)];
    pub const SCREEN_CONTACT: &[(Target, Use)] = &[(Depth, DepthRead), (Mask, ColorTarget)];
    pub const SCREEN_CONTACT_VIEW: &[(Target, Use)] = &[(Depth, DepthRead), (Ao, ColorTarget)];
    /// The same two, reading which surfaces cast.
    pub const SCREEN_CONTACT_CASTS: &[(Target, Use)] = &[(Depth, DepthRead), (AoRaw, PixelRead), (Mask, ColorTarget)];
    pub const SCREEN_CONTACT_VIEW_CASTS: &[(Target, Use)] =
        &[(Depth, DepthRead), (AoRaw, PixelRead), (Ao, ColorTarget)];
    pub const LIT: &[(Target, Use)] = &[
        (Depth, DepthWrite),
        (SunMaps, ShaderRead),
        (SpotMaps, ShaderRead),
        (Mask, PixelRead),
        (Ao, PixelRead),
        (Light, ColorTarget),
    ];
    pub const DEBUG_VIEW: &[(Target, Use)] =
        &[(Depth, DepthWrite), (SunMaps, ShaderRead), (SpotMaps, ShaderRead), (Ao, PixelRead), (Colors, ColorTarget)];
    /// The sky, the see-through objects and the particles (which sample the depth they are tested against).
    pub const OVER_LIGHT: &[(Target, Use)] =
        &[(Depth, DepthRead), (SunMaps, ShaderRead), (SpotMaps, ShaderRead), (Light, ColorTarget)];
    pub const METER: &[(Target, Use)] = &[(Light, ShaderRead), (Meter, Storage)];
    pub const TONE: &[(Target, Use)] = &[(Light, ShaderRead), (Meter, ShaderRead), (Colors, ColorTarget)];
    pub const POST: &[(Target, Use)] = &[(Colors, PixelRead), (Output, ColorTarget)];
    pub const READ_BACK: &[(Target, Use)] = &[(Output, CopySource)];
}
