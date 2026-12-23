use derive_more::{Deref, From, Into};

mod dimensional_types;
mod layout_contracts;
mod layouter;
mod layouters;

pub use dimensional_types::*;
pub use layout_contracts::*;
pub use layouter::*;
pub use layouters::*;

#[derive(Debug, Copy, Clone, From, Into, Deref, Default)]
pub struct LayoutAxis(usize);

impl LayoutAxis {
    pub const HORIZONTAL: Self = Self(0);
    pub const VERTICAL: Self = Self(1);
    pub const DEPTH: Self = Self(2);
}

mod geometry_interop {
    use massive_geometry::{PointPx, RectPx, Size3, SizePx, Vector3};

    use crate::{Offset, Rect, Size};

    impl From<Size<3>> for Size3 {
        fn from(value: Size<3>) -> Self {
            let [width, height, depth] = value.0.map(f64::from);
            Size3::new(Vector3::new(width, height, depth))
        }
    }

    impl From<SizePx> for Size<2> {
        fn from(value: SizePx) -> Self {
            [value.width, value.height].into()
        }
    }

    /// A size without depth.
    impl From<SizePx> for Size<3> {
        fn from(value: SizePx) -> Self {
            [value.width, value.height, 0].into()
        }
    }

    impl From<PointPx> for Offset<2> {
        fn from(value: PointPx) -> Self {
            [value.x, value.y].into()
        }
    }

    impl From<Rect<2>> for RectPx {
        fn from(value: Rect<2>) -> Self {
            let [x, y] = value.offset.into();
            let [w, h] = value.size.into();
            RectPx::new((x, y).into(), (w as i32, h as i32).into())
        }
    }
}
