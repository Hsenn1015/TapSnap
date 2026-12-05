/// Screen coordinates in physical pixels, with exclusive right and bottom edges.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Rows run top to bottom, with four bytes (blue, green, red, alpha) per pixel.
#[derive(Clone, Debug)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Frame {
    pub(crate) fn byte_len(width: u32, height: u32) -> Option<usize> {
        (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)
    }

    pub fn crop(&self, rect: Rect) -> Option<Self> {
        if Self::byte_len(self.width, self.height)? != self.bgra.len() {
            return None;
        }
        let left = i64::from(rect.left.max(self.x));
        let top = i64::from(rect.top.max(self.y));
        let right = i64::from(rect.right).min(i64::from(self.x) + i64::from(self.width));
        let bottom = i64::from(rect.bottom).min(i64::from(self.y) + i64::from(self.height));
        if right <= left || bottom <= top {
            return None;
        }

        let width = (right - left) as u32;
        let height = (bottom - top) as u32;
        let stride = self.width as usize * 4;
        let offset =
            (top - i64::from(self.y)) as usize * stride + (left - i64::from(self.x)) as usize * 4;
        let mut pixels = Vec::with_capacity(Self::byte_len(width, height)?);
        for row in 0..height as usize {
            let start = offset + row * stride;
            pixels.extend_from_slice(&self.bgra[start..start + width as usize * 4]);
        }
        Some(Self {
            x: left as i32,
            y: top as i32,
            width,
            height,
            bgra: pixels,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop() -> Frame {
        Frame {
            x: -2,
            y: -1,
            width: 4,
            height: 2,
            bgra: (0..8).flat_map(|blue| [blue, 0, 0, 255]).collect(),
        }
    }

    #[test]
    fn crops_across_the_origin_in_screen_coordinates() {
        let result = desktop()
            .crop(Rect {
                left: -1,
                top: -1,
                right: 1,
                bottom: 1,
            })
            .unwrap();
        assert_eq!(
            (result.x, result.y, result.width, result.height),
            (-1, -1, 2, 2)
        );
        assert_eq!(
            result.bgra,
            [1, 0, 0, 255, 2, 0, 0, 255, 5, 0, 0, 255, 6, 0, 0, 255]
        );
    }

    #[test]
    fn clips_to_the_last_visible_row_and_column() {
        let result = desktop()
            .crop(Rect {
                left: 1,
                top: 0,
                right: 20,
                bottom: 10,
            })
            .unwrap();
        assert_eq!((result.width, result.height), (1, 1));
        assert_eq!(result.bgra, [7, 0, 0, 255]);
    }

    #[test]
    fn rejects_empty_disjoint_and_incomplete_images() {
        let mut frame = desktop();
        assert!(frame
            .crop(Rect {
                left: -1,
                top: 0,
                right: -1,
                bottom: 1
            })
            .is_none());
        assert!(frame
            .crop(Rect {
                left: -8,
                top: 0,
                right: -2,
                bottom: 1
            })
            .is_none());
        frame.bgra.pop();
        assert!(frame
            .crop(Rect {
                left: -1,
                top: 0,
                right: 0,
                bottom: 1
            })
            .is_none());
    }
}
