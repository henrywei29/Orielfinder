//! Owned arena. Retired generations never alias a subsequently inserted element.
use crate::layout::Layout;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElementId {
    pub index: u32,
    pub gen: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Container,
    Button,
    Text,
    EditHost,
    Placeholder,
}

pub struct Element {
    pub kind: Kind,
    pub parent: Option<ElementId>,
    children: Vec<ElementId>,
    pub visible: bool,
    pub enabled: bool,
    pub focusable: bool,
    pub layout: Layout,
    pub text: String,
}
impl Element {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            parent: None,
            children: Vec::new(),
            visible: true,
            enabled: true,
            focusable: matches!(kind, Kind::Button | Kind::EditHost | Kind::Placeholder),
            layout: Layout::default(),
            text: String::new(),
        }
    }
    pub fn children(&self) -> &[ElementId] {
        &self.children
    }
}
struct Slot {
    gen: u32,
    element: Option<Element>,
}
pub struct Tree {
    slots: Vec<Slot>,
}
impl Tree {
    pub fn new(mut root: Element) -> Self {
        root.parent = None;
        root.children.clear();
        Self {
            slots: vec![Slot {
                gen: 0,
                element: Some(root),
            }],
        }
    }
    pub fn root(&self) -> ElementId {
        ElementId { index: 0, gen: 0 }
    }
    pub fn get(&self, id: ElementId) -> Option<&Element> {
        self.slots
            .get(id.index as usize)
            .filter(|s| s.gen == id.gen)?
            .element
            .as_ref()
    }
    pub fn get_mut(&mut self, id: ElementId) -> Option<&mut Element> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|s| s.gen == id.gen)?
            .element
            .as_mut()
    }
    pub fn insert(&mut self, parent: Option<ElementId>, mut element: Element) -> Option<ElementId> {
        let parent = parent?;
        self.get(parent)?;
        element.parent = Some(parent);
        element.children.clear();
        let index = self
            .slots
            .iter()
            .position(|s| s.element.is_none() && s.gen < u32::MAX)
            .unwrap_or(self.slots.len());
        let index_u32 = u32::try_from(index).ok()?;
        let gen = if let Some(slot) = self.slots.get_mut(index) {
            slot.element = Some(element);
            slot.gen
        } else {
            self.slots.push(Slot {
                gen: 0,
                element: Some(element),
            });
            0
        };
        let id = ElementId {
            index: index_u32,
            gen,
        };
        self.get_mut(parent)?.children.push(id);
        Some(id)
    }
    pub fn remove(&mut self, id: ElementId) -> bool {
        if id == self.root() {
            return false;
        }
        let Some(element) = self.get(id) else {
            return false;
        };
        let children = element.children.clone();
        let parent = element.parent;
        for child in children {
            self.remove(child);
        }
        if let Some(parent) = parent.and_then(|p| self.get_mut(p)) {
            parent.children.retain(|child| *child != id);
        }
        if let Some(slot) = self.slots.get_mut(id.index as usize) {
            slot.element = None;
            slot.gen = slot.gen.saturating_add(1);
        }
        true
    }
    /// Preorder of visible nodes, with ancestor enabled state propagated.
    pub fn visible_order(&self) -> Vec<(ElementId, bool)> {
        let mut out = Vec::new();
        self.walk_visible(|id, enabled| {
            out.push((id, enabled));
            true
        });
        out
    }
    /// Returning false skips the children of this element.
    pub(crate) fn walk_visible(&self, mut visitor: impl FnMut(ElementId, bool) -> bool) {
        fn visit(
            tree: &Tree,
            id: ElementId,
            enabled: bool,
            visitor: &mut impl FnMut(ElementId, bool) -> bool,
        ) {
            let Some(e) = tree.get(id).filter(|e| e.visible) else {
                return;
            };
            let enabled = enabled && e.enabled;
            if visitor(id, enabled) {
                for child in e.children() {
                    visit(tree, *child, enabled, visitor);
                }
            }
        }
        visit(self, self.root(), true, &mut visitor);
    }
}
