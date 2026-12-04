//! Minimal Vulkan-flavoured value types.
//!
//! The port must not include Vulkan headers or link the loader, so the handful
//! of enums, flags and extents the glue compares are re-declared here with the
//! same discriminants/bit values as `vulkan_core.h`. Only what the macOS glue
//! actually names or compares is present.

/// `VkFormat` values the macOS WSI paths know about.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Format {
    /// `VK_FORMAT_B8G8R8A8_UNORM`
    B8g8r8a8Unorm,
    /// `VK_FORMAT_B8G8R8A8_SRGB`
    B8g8r8a8Srgb,
    /// `VK_FORMAT_R8G8B8A8_UNORM`
    R8g8b8a8Unorm,
    /// `VK_FORMAT_R8G8B8A8_SRGB`
    R8g8b8a8Srgb,
    /// `VK_FORMAT_A2B10G10R10_UNORM_PACK32`
    A2b10g10r10UnormPack32,
    /// `VK_FORMAT_R16G16B16A16_SFLOAT`; recognised by the enum but in neither
    /// macOS scan-out table, used to exercise the rejection paths.
    R16g16b16a16Sfloat,
}

impl Format {
    pub const fn name(self) -> &'static str {
        match self {
            Format::B8g8r8a8Unorm => "VK_FORMAT_B8G8R8A8_UNORM",
            Format::B8g8r8a8Srgb => "VK_FORMAT_B8G8R8A8_SRGB",
            Format::R8g8b8a8Unorm => "VK_FORMAT_R8G8B8A8_UNORM",
            Format::R8g8b8a8Srgb => "VK_FORMAT_R8G8B8A8_SRGB",
            Format::A2b10g10r10UnormPack32 => "VK_FORMAT_A2B10G10R10_UNORM_PACK32",
            Format::R16g16b16a16Sfloat => "VK_FORMAT_R16G16B16A16_SFLOAT",
        }
    }

    /// True for the two sRGB encodings; both scan out through the same window
    /// format word as their UNORM twin (`nvk_macos_wsi.c:69-73`).
    pub const fn is_srgb(self) -> bool {
        matches!(self, Format::B8g8r8a8Srgb | Format::R8g8b8a8Srgb)
    }

    pub const fn is_bgra(self) -> bool {
        matches!(self, Format::B8g8r8a8Unorm | Format::B8g8r8a8Srgb)
    }
}

/// `VkColorSpaceKHR`. Both macOS surfaces offer only the nonlinear sRGB space.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorSpace {
    /// `VK_COLOR_SPACE_SRGB_NONLINEAR_KHR`
    SrgbNonlinear,
}

/// `VkPresentModeKHR`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresentMode {
    /// `VK_PRESENT_MODE_IMMEDIATE_KHR`
    Immediate,
    /// `VK_PRESENT_MODE_MAILBOX_KHR`
    Mailbox,
    /// `VK_PRESENT_MODE_FIFO_KHR`
    Fifo,
    /// `VK_PRESENT_MODE_FIFO_RELAXED_KHR`
    FifoRelaxed,
}

impl PresentMode {
    pub const fn name(self) -> &'static str {
        match self {
            PresentMode::Immediate => "VK_PRESENT_MODE_IMMEDIATE_KHR",
            PresentMode::Mailbox => "VK_PRESENT_MODE_MAILBOX_KHR",
            PresentMode::Fifo => "VK_PRESENT_MODE_FIFO_KHR",
            PresentMode::FifoRelaxed => "VK_PRESENT_MODE_FIFO_RELAXED_KHR",
        }
    }

    /// Both FIFO modes pace to vblank; IMMEDIATE/MAILBOX do not.
    pub const fn is_fifo(self) -> bool {
        matches!(self, PresentMode::Fifo | PresentMode::FifoRelaxed)
    }
}

/// `VkExtent2D`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Extent2D {
    pub width: u32,
    pub height: u32,
}

impl Extent2D {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub const fn is_zero(self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// `VkOffset2D`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Offset2D {
    pub x: i32,
    pub y: i32,
}

/// `VkRect2D`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect2D {
    pub offset: Offset2D,
    pub extent: Extent2D,
}

impl Rect2D {
    pub const fn new(offset: Offset2D, extent: Extent2D) -> Self {
        Self { offset, extent }
    }
}

/// `VkSurfaceTransformFlagBitsKHR` (only the identity bit is ever advertised).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SurfaceTransform {
    /// `VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR`
    Identity,
}

/// `VkCompositeAlphaFlagBitsKHR` (only opaque is advertised).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompositeAlpha {
    /// `VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR`
    Opaque,
}

/// `VkImageUsageFlags` bits the WSI code touches.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct ImageUsage(pub u32);

impl ImageUsage {
    pub const TRANSFER_SRC: Self = Self(0x0000_0001);
    pub const TRANSFER_DST: Self = Self(0x0000_0002);
    pub const SAMPLED: Self = Self(0x0000_0004);
    pub const STORAGE: Self = Self(0x0000_0008);
    pub const COLOR_ATTACHMENT: Self = Self(0x0000_0010);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// `VkImageCreateFlags` bits relevant to the macOS sparse rejection.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct ImageCreateFlags(pub u32);

impl ImageCreateFlags {
    pub const SPARSE_BINDING: Self = Self(0x0000_0001);
    pub const SPARSE_RESIDENCY: Self = Self(0x0000_0002);
    pub const SPARSE_ALIASED: Self = Self(0x0000_0004);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// True when any sparse creation bit is set.
    pub const fn any_sparse(self) -> bool {
        self.0 & (Self::SPARSE_BINDING.0 | Self::SPARSE_RESIDENCY.0 | Self::SPARSE_ALIASED.0) != 0
    }
}

/// `VkQueueFlagBits`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct QueueFlags(pub u32);

impl QueueFlags {
    pub const GRAPHICS: Self = Self(0x0000_0001);
    pub const COMPUTE: Self = Self(0x0000_0002);
    pub const TRANSFER: Self = Self(0x0000_0004);
    pub const SPARSE_BINDING: Self = Self(0x0000_0008);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// One entry of `VkQueueFamilyProperties`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueueFamily {
    pub flags: QueueFlags,
    pub queue_count: u32,
}

/// `VkMemoryPropertyFlags` bits the WSI memory-type selection names.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct MemoryPropertyFlags(pub u32);

impl MemoryPropertyFlags {
    pub const DEVICE_LOCAL: Self = Self(0x0000_0001);
    pub const HOST_VISIBLE: Self = Self(0x0000_0002);
    pub const HOST_COHERENT: Self = Self(0x0000_0004);
    pub const HOST_CACHED: Self = Self(0x0000_0008);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}
