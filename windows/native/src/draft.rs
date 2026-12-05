use super::{absolute_region, Frame, Mark, Session, Tool, HWND, RECT};
use std::{cell::RefCell, rc::Rc, time::SystemTime};

#[derive(Clone)]
pub(super) struct Document {
    pub screen: Rc<Frame>,
    pub crop: Option<RECT>,
    pub marks: Vec<Mark>,
    pub captured_at: SystemTime,
    pub source_name: Option<String>,
}

impl Document {
    pub(super) fn image(frame: Frame) -> Self {
        Self {
            screen: Rc::new(frame),
            crop: None,
            marks: Vec::new(),
            captured_at: SystemTime::now(),
            source_name: None,
        }
    }

    fn editor(s: &Session) -> Result<Self, String> {
        let mut marks = s.marks.clone();
        let (screen, crop) = if s.view.is_some() {
            (s.screen.clone(), s.region)
        } else {
            // A selection is a new source image. Never retain the virtual desktop.
            let region = absolute_region(s)?;
            let frame = s.screen.crop(region).ok_or("无法裁切截图。")?;
            for mark in &mut marks {
                mark.translate(s.screen.x - frame.x, s.screen.y - frame.y);
            }
            (Rc::new(frame), None)
        };
        Ok(Self {
            screen,
            crop,
            marks,
            captured_at: s.draft.captured_at,
            source_name: Some(s.source_name.clone()),
        })
    }
}

impl Mark {
    pub(super) fn translate(&mut self, x: i32, y: i32) {
        for point in &mut self.points {
            point.x += x;
            point.y += y;
        }
    }

    fn private(&self) -> bool {
        matches!(self.tool, Tool::Blackout | Tool::Mosaic)
    }
}

pub(super) struct Ticket {
    pub id: Option<u64>,
    captured_at: SystemTime,
    protected: bool,
}

impl Ticket {
    pub fn new(captured_at: SystemTime) -> Self {
        Self {
            id: None,
            captured_at,
            protected: false,
        }
    }

    pub(super) fn protect(&mut self) {
        self.protected = true;
        RECENT.with_borrow_mut(|slot| {
            if self.id == Some(slot.sequence) {
                slot.document = None;
                slot.editor = None;
            }
        });
    }

    pub fn added(&mut self, mark: &Mark) {
        if mark.private() {
            self.protect();
        }
    }
}

// The WPF editor keeps one process-local draft. An older editor can remain open.
#[derive(Default)]
struct Recent {
    sequence: u64,
    document: Option<Document>,
    editor: Option<HWND>,
}
thread_local! { static RECENT: RefCell<Recent> = RefCell::default(); }

pub(super) fn available() -> bool {
    RECENT.with_borrow(|slot| slot.document.is_some())
}

pub(super) fn active() -> Option<HWND> {
    RECENT.with_borrow(|slot| slot.editor)
}

pub(super) fn recent() -> Option<(u64, Document)> {
    RECENT.with_borrow(|slot| Some((slot.sequence, slot.document.clone()?)))
}

pub(super) fn begin() -> u64 {
    RECENT.with_borrow_mut(|slot| {
        slot.sequence += 1;
        slot.document = None;
        slot.editor = None;
        slot.sequence
    })
}

pub(super) fn activate(id: u64, window: HWND) -> Option<u64> {
    RECENT.with_borrow_mut(|slot| {
        if slot.sequence != id {
            return None;
        }
        slot.sequence += 1;
        slot.editor = Some(window);
        Some(slot.sequence)
    })
}

pub(super) fn save(id: u64, document: Document) {
    RECENT.with_borrow_mut(|slot| {
        if slot.sequence == id {
            slot.document = Some(document);
        }
    });
}

pub(super) fn prepare(s: &mut Session, window: HWND, sensitive: bool) -> Result<(), String> {
    if s.draft.id.is_none() && s.from_desktop {
        s.draft.id = Some(begin());
    }
    let Some(id) = s.draft.id else {
        return Ok(());
    };
    if sensitive || s.draft.protected {
        s.draft.protect();
    } else if RECENT.with_borrow(|slot| slot.sequence == id) {
        save(id, Document::editor(s)?);
        if s.view.is_some() {
            RECENT.with_borrow_mut(|slot| slot.editor = Some(window));
        }
    }
    Ok(())
}

pub(super) fn approved(s: &Session, frame: &Frame, reviewed: bool) {
    if !s.draft.protected || (!reviewed && !s.marks.iter().any(Mark::private)) {
        return;
    }
    if let Some(id) = s
        .draft
        .id
        .filter(|&id| RECENT.with_borrow(|slot| slot.sequence == id))
    {
        let mut document = Document::image(frame.clone());
        document.captured_at = s.draft.captured_at;
        document.source_name = Some(s.source_name.clone());
        save(id, document);
    }
}

pub(super) fn close(s: &Session, window: HWND) {
    if s.view.is_some() && !s.draft.protected {
        if let Some(id) = s
            .draft
            .id
            .filter(|&id| RECENT.with_borrow(|slot| slot.sequence == id))
        {
            if let Ok(document) = Document::editor(s) {
                save(id, document);
            }
        }
    }
    RECENT.with_borrow_mut(|slot| {
        if slot.editor == Some(window) {
            slot.editor = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::{tests::selection, POINT};
    use super::*;
    use std::ptr;

    fn mark(tool: Tool) -> Mark {
        Mark {
            tool,
            points: vec![POINT { x: 3, y: 2 }, POINT { x: 5, y: 3 }],
            text: String::new(),
            style: Default::default(),
        }
    }

    #[test]
    fn selection_retains_only_the_original_selected_pixels_and_independent_marks() {
        let mut s = selection();
        s.source_name = "Fixture".into();
        for (i, p) in Rc::get_mut(&mut s.screen)
            .unwrap()
            .bgra
            .chunks_exact_mut(4)
            .enumerate()
        {
            p[0] = i as u8;
        }
        s.add(mark(Tool::Arrow));
        prepare(&mut s, ptr::null_mut(), false).unwrap();
        let (_, document) = recent().unwrap();
        assert_eq!(
            (
                document.screen.x,
                document.screen.y,
                document.screen.width,
                document.screen.height
            ),
            (-98, -7, 5, 3)
        );
        assert_eq!(document.screen.bgra[0], 10);
        assert_eq!(document.screen.bgra.len(), 5 * 3 * 4);
        assert_eq!(document.captured_at, s.draft.captured_at);
        assert_eq!(document.source_name.as_deref(), Some("Fixture"));
        assert!(document.crop.is_none());
        let p = document.marks[0].points[0];
        assert_eq!((p.x, p.y), (1, 1));
        assert_eq!(s.marks[0].points[0].x, 3);
    }

    #[test]
    fn window_close_keeps_editable_crop_and_never_replaces_a_newer_capture() {
        let mut editor = selection();
        editor.view = Some(super::super::super::editor_view::View::new());
        let hwnd = 1usize as HWND;
        prepare(&mut editor, hwnd, false).unwrap();
        assert_eq!(active(), Some(hwnd));
        editor.add(mark(Tool::Pen));
        close(&editor, hwnd);
        let (id, document) = recent().unwrap();
        assert!(Rc::ptr_eq(&editor.screen, &document.screen));
        assert_eq!(document.crop.unwrap().left, 2);
        assert_eq!(document.marks.len(), 1);
        assert!(active().is_none());
        let new_id = activate(id, hwnd).unwrap();
        assert_ne!(new_id, id);
        let mut newer = selection();
        prepare(&mut newer, ptr::null_mut(), false).unwrap();
        let latest = newer.draft.id.unwrap();
        close(&editor, hwnd);
        assert_eq!(recent().unwrap().0, latest);
        assert!(recent().unwrap().1.marks.is_empty());
    }

    #[test]
    fn privacy_discards_original_and_undo_cannot_bring_it_back_to_the_recent_slot() {
        let mut s = selection();
        prepare(&mut s, ptr::null_mut(), false).unwrap();
        assert!(available());
        s.add(mark(Tool::Blackout));
        assert!(!available());
        s.marks.clear();
        approved(&s, &s.screen, false);
        close(&s, ptr::null_mut());
        assert!(!available());
        let mut masked = (*s.screen).clone();
        masked.bgra.fill(0);
        approved(&s, &masked, true);
        let (_, document) = recent().unwrap();
        assert!(document.marks.is_empty() && document.crop.is_none());
        assert!(document.screen.bgra.iter().all(|&b| b == 0));
        assert!(!Rc::ptr_eq(&document.screen, &s.screen));
    }

    #[test]
    fn editing_an_imported_file_does_not_displace_or_clear_recent_screenshot() {
        let mut shot = selection();
        prepare(&mut shot, ptr::null_mut(), false).unwrap();
        let (id, original) = recent().unwrap();
        let mut external = selection();
        external.from_desktop = false;
        external.view = Some(super::super::super::editor_view::View::new());
        external.add(mark(Tool::Blackout));
        prepare(&mut external, ptr::null_mut(), true).unwrap();
        approved(&external, &external.screen, true);
        close(&external, ptr::null_mut());
        let (current, document) = recent().unwrap();
        assert_eq!(current, id);
        assert!(Rc::ptr_eq(&document.screen, &original.screen));
    }
}
