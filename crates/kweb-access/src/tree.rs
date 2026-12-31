//! The documents of a view, put together in Kite's process, and what happens in them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use crate::page::{Id, Item, Lines, Node, Place, Rect, Relation, Role, Selection, State, States, Text, Update, ROOT, STATE_NAMES};
use crate::table::{Given, Grid};
use crate::text::{difference, Flow, What};

/// Something that has an address on the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ref {
    Nothing,
    /// The program.
    Program,
    /// The view the pages are in.
    View,
    /// An element of a page.
    Node(u64, Id),
    /// The same as a link in the text it is in. (An object of its own on the bus: libatspi
    /// takes what is at one path for one thing, an accessible or a hyperlink.)
    Link(u64, Id),
}

/// A value of an answer or an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Short(i16),
    Int(i32),
    Uint(u32),
    Bool(bool),
    Double(f64),
    Text(String),
    Ref(Ref),
    Refs(Vec<Ref>),
    Uints(Vec<u32>),
    Ints(Vec<i32>),
    Strings(Vec<String>),
    /// a{ss}
    Pairs(Vec<(String, String)>),
    /// a(ua(so))
    Relations(Vec<(u32, Vec<Ref>)>),
    /// (iiii)
    Rect(i32, i32, i32, i32),
    /// (ii)
    Two(i32, i32),
    /// a(sss)
    Actions(Vec<(String, String, String)>),
    /// a((so)i(so)ib)
    Selections(Vec<(Ref, i32, Ref, i32, bool)>),
    /// a(iisv), the last of them a string.
    Ranges(Vec<(i32, i32, String, String)>),
    /// v
    Any(Box<Val>),
    /// a{sv}
    Properties(Vec<(&'static str, Val)>),
}

/// A signal of AT-SPI: `org.a11y.atspi.Event.<group>.<name>` of `at`.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: Ref,
    pub group: &'static str,
    pub name: &'static str,
    pub detail: String,
    pub one: i32,
    pub two: i32,
    pub with: Val,
}

impl Event {
    fn new(at: Ref, name: &'static str, detail: impl Into<String>, one: i32, two: i32, with: Val) -> Event {
        Event { at, group: "Object", name, detail: detail.into(), one, two, with }
    }

    fn state(at: Ref, state: State, on: bool) -> Event {
        let name = STATE_NAMES.iter().find(|(known, _)| *known == state).map_or("", |known| known.1);
        Event::new(at, "StateChanged", name, on.into(), 0, Val::Int(0))
    }
}

type Reversed = HashMap<Id, Vec<(Relation, Id)>>;

#[derive(Default)]
pub struct Page {
    items: HashMap<Id, Item>,
    parents: HashMap<Id, Id>,
    pub focus: Id,
    pub selection: Option<Selection>,
    pub loading: bool,
    pub address: String,
    pub title: String,
    pub kind: String,
    pub size: (f32, f32),
    // What was found out from the above and holds until the next change.
    flows: RefCell<HashMap<Id, Arc<Flow>>>,
    grids: RefCell<HashMap<Id, Arc<Grid>>>,
    reversed: RefCell<Option<Arc<Reversed>>>,
}

impl Page {
    pub fn node(&self, id: Id) -> Option<&Node> {
        match self.items.get(&id) {
            Some(Item::Node(node)) => Some(node),
            _ => None,
        }
    }

    pub fn text(&self, id: Id) -> Option<&Text> {
        match self.items.get(&id) {
            Some(Item::Text(text)) => Some(text),
            _ => None,
        }
    }

    pub fn parent(&self, id: Id) -> Option<Id> {
        self.parents.get(&id).copied()
    }

    /// The elements in one, without the texts.
    pub fn children<'a>(&'a self, node: &'a Node) -> impl DoubleEndedIterator<Item = &'a Node> + 'a {
        node.children.iter().filter(|id| self.is_child(**id, node.id)).filter_map(|id| self.node(*id))
    }

    /// (One that several say is theirs is the last one's: the way down would else not end.)
    fn is_child(&self, id: Id, of: Id) -> bool {
        self.parents.get(&id) == Some(&of)
    }

    fn is_in(&self, id: Id, ancestor: Id) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == ancestor {
                return true;
            }
            at = self.parent(id);
        }
        false
    }

    /// All elements under one, in the order of the page.
    pub fn below<'a>(&'a self, node: &'a Node) -> impl Iterator<Item = &'a Node> + 'a {
        let mut next: Vec<&Node> = self.children(node).rev().collect();
        std::iter::from_fn(move || {
            let node = next.pop()?;
            next.extend(self.children(node).rev());
            Some(node)
        })
    }

    /// Whether a line begins with an element that is in a line, and whether one begins
    /// further on in it.
    fn lines_in(&self, node: &Node, deep: u32) -> (bool, bool) {
        if node.lines != Lines::Inline || deep > MOST_DEEP {
            return (node.starts_line, false);
        }
        let (mut begins, mut wraps, mut any) = (node.starts_line, false, false);
        for child in node.children.iter().filter(|child| self.is_child(**child, node.id)) {
            let (first, later, empty) = match self.items.get(child) {
                Some(Item::Text(text)) => {
                    let mut starts = text.lines.iter().filter(|line| line.starts_line);
                    let first = starts.clone().next().is_some_and(|line| line.start == 0);
                    (first, starts.nth(first.into()).is_some(), text.is_empty())
                }
                Some(Item::Node(child)) => {
                    let (first, later) = self.lines_in(child, deep + 1);
                    (first || child.lines == Lines::Block, later || child.lines == Lines::Block, false)
                }
                None => continue,
            };
            if any {
                wraps |= first;
            } else {
                begins |= first;
            }
            wraps |= later;
            any |= !empty;
        }
        (begins, wraps)
    }

    /// The text of an element; `None` for one that has none.
    pub fn flow(&self, id: Id) -> Option<Arc<Flow>> {
        if let Some(flow) = self.flows.borrow().get(&id) {
            return Some(flow.clone());
        }
        let node = self.node(id).filter(|node| !node.no_text)?;
        let mut flow = Flow::default();
        // The bullet of a list is beside the lines, and in the first of them for who reads.
        let mut after_bullet = false;
        for (index, child) in node.children.iter().enumerate().filter(|(_, child)| self.is_child(**child, id)) {
            let goes_on = std::mem::take(&mut after_bullet);
            match self.items.get(child) {
                Some(Item::Text(text)) => {
                    let starts = text.lines.iter().filter(|line| line.starts_line && !(goes_on && line.start == 0));
                    flow.add_text(*child, &text.text, starts.map(|line| line.start as usize).collect());
                    after_bullet = index == 0 && text.look.generated && node.role == Role::ListItem;
                }
                Some(Item::Node(child)) => {
                    let (begins, wraps) = self.lines_in(child, 0);
                    let begins = begins && !goes_on;
                    flow.add_child(child.id, index as u32, child.lines == Lines::Block, begins, wraps);
                }
                None => {}
            }
        }
        let flow = Arc::new(flow);
        self.flows.borrow_mut().insert(id, flow.clone());
        Some(flow)
    }

    /// The table an element is of, and it if it is one.
    pub fn table_around(&self, id: Id) -> Option<&Node> {
        let mut at = Some(id);
        while let Some(node) = at.and_then(|id| self.node(id)) {
            if matches!(node.role, Role::Table | Role::TreeTable) {
                return Some(node);
            }
            at = self.parent(node.id);
        }
        None
    }

    pub fn grid(&self, table: Id) -> Option<Arc<Grid>> {
        if let Some(grid) = self.grids.borrow().get(&table) {
            return Some(grid.clone());
        }
        let node = self.node(table).filter(|node| matches!(node.role, Role::Table | Role::TreeTable))?;
        // (What is between a table and its rows, and a row and its cells: groups of rows, and
        // what is nothing in particular. Not another table.)
        fn find<'a>(page: &'a Page, node: &'a Node, wanted: &dyn Fn(Role) -> bool, found: &mut Vec<&'a Node>) {
            let mut next: Vec<&Node> = page.children(node).rev().collect();
            while let Some(child) = next.pop() {
                if wanted(child.role) {
                    found.push(child);
                } else if !matches!(child.role, Role::Table | Role::TreeTable) {
                    next.extend(page.children(child).rev());
                }
            }
        }
        let mut rows = vec![];
        find(self, node, &|role| role == Role::TableRow, &mut rows);
        let rows: Vec<Vec<Given>> = rows
            .iter()
            .map(|row| {
                let mut cells = vec![];
                find(self, row, &|role| matches!(role, Role::TableCell | Role::ColumnHeader | Role::RowHeader), &mut cells);
                let given = |cell: &&Node| {
                    let (rows, columns) = cell.span.unwrap_or((1, 1));
                    Given { id: cell.id, rows, columns, row_header: cell.role == Role::RowHeader, column_header: cell.role == Role::ColumnHeader }
                };
                cells.iter().map(given).collect()
            })
            .collect();
        let grid = Arc::new(Grid::new(&rows));
        self.grids.borrow_mut().insert(table, grid.clone());
        Some(grid)
    }

    /// What an element is to others and others to it.
    pub fn relations(&self, id: Id) -> Vec<(Relation, Vec<Id>)> {
        let reversed = self
            .reversed
            .borrow_mut()
            .get_or_insert_with(|| {
                let mut reversed = Reversed::new();
                for item in self.items.values() {
                    let Item::Node(node) = item else { continue };
                    for (relation, others) in &node.relations {
                        for other in others {
                            if let Some(opposite) = relation.opposite() {
                                reversed.entry(*other).or_default().push((opposite, node.id));
                            }
                        }
                    }
                }
                reversed.values_mut().for_each(|those| those.sort_unstable());
                Arc::new(reversed)
            })
            .clone();
        let own = self.node(id).into_iter().flat_map(|node| &node.relations).flat_map(|(relation, others)| others.iter().map(|other| (*relation, *other)));
        let mut found: Vec<(Relation, Vec<Id>)> = vec![];
        for (relation, other) in own.chain(reversed.get(&id).into_iter().flatten().copied()) {
            if self.node(other).is_none() {
                continue;
            }
            match found.iter_mut().find(|(known, _)| *known == relation) {
                Some((_, others)) if others.contains(&other) => {}
                Some((_, others)) => others.push(other),
                None => found.push((relation, vec![other])),
            }
        }
        found
    }

    /// Where a place is, in the text of the element that has it.
    pub fn offset_of(&self, place: Place) -> Option<(Id, usize)> {
        match self.items.get(&place.at)? {
            Item::Text(text) => {
                let holder = self.parent(place.at)?;
                Some((holder, self.flow(holder)?.start_of_text(place.at)? + (place.offset as usize).min(text.len())))
            }
            Item::Node(node) => {
                let Some(flow) = self.flow(node.id) else {
                    let holder = self.parent(node.id)?;
                    return Some((holder, self.flow(holder)?.start_of_child(node.id)? + usize::from(place.offset > 0)));
                };
                let before = node.children.iter().take(place.offset as usize);
                Some((node.id, before.map(|child| self.text(*child).map_or(1, Text::len)).sum::<usize>().min(flow.len())))
            }
        }
    }

    /// The place before a character of an element's text.
    pub fn place_of(&self, id: Id, offset: usize) -> Option<Place> {
        let flow = self.flow(id)?;
        let whole = Place { at: id, offset: self.node(id)?.children.len() as u32 };
        // (At the end of a text before an element too: the caret stays in the text.)
        let end = flow.pieces.iter().rfind(|piece| matches!(piece.what, What::Text(_)) && piece.start + piece.len == offset && piece.len > 0);
        Some(match flow.piece_at(offset).or(end) {
            Some(piece) => match (piece.what, end) {
                (What::Text(text), _) => Place { at: text, offset: (offset - piece.start) as u32 },
                (What::Child(..), Some(end)) => match end.what {
                    What::Text(text) => Place { at: text, offset: end.len as u32 },
                    What::Child(..) => whole,
                },
                (What::Child(_, index), None) => Place { at: id, offset: index },
            },
            None => whole,
        })
    }

    /// Which children lead to a place: for telling which of two is first.
    fn path(&self, place: (Id, usize)) -> Vec<usize> {
        let mut path = vec![place.1 * 2];
        let mut at = place.0;
        while let Some(parent) = self.parent(at) {
            // (What is in an element comes after the place before it, and before the one after.)
            path.push(self.flow(parent).and_then(|flow| flow.start_of_child(at)).unwrap_or(0) * 2 + 1);
            at = parent;
        }
        path.reverse();
        path
    }

    /// What of an element's text is selected.
    pub fn selected_in(&self, id: Id) -> Option<(usize, usize)> {
        let selection = self.selection?;
        let (anchor, focus) = (self.offset_of(selection.anchor)?, self.offset_of(selection.focus)?);
        if anchor == focus {
            return None;
        }
        let (mut from, mut to) = (self.path(anchor), self.path(focus));
        if from > to {
            std::mem::swap(&mut from, &mut to);
        }
        let flow = self.flow(id)?;
        let mut own = self.path((id, 0));
        own.pop();
        let part = |path: &[usize], end: bool| {
            if let Some(rest) = path.strip_prefix(own.as_slice()) {
                (rest[0] / 2 + usize::from(end && rest[0] % 2 == 1)).min(flow.len())
            } else if path < own.as_slice() {
                0
            } else {
                flow.len()
            }
        };
        let (start, end) = (part(&from, false), part(&to, true));
        (start < end).then_some((start, end))
    }

    /// Where the caret is, for an element it is in.
    pub fn caret_in(&self, id: Id) -> Option<usize> {
        let (holder, offset) = self.offset_of(self.selection?.focus)?;
        if holder == id {
            return Some(offset);
        }
        let mut at = holder;
        while let Some(parent) = self.parent(at) {
            if parent == id {
                return self.flow(id)?.start_of_child(at);
            }
            at = parent;
        }
        None
    }

    fn put(&mut self, item: Item) {
        let id = item.id();
        if let Some(Item::Node(old)) = self.items.get(&id) {
            for child in &old.children {
                if self.parents.get(child) == Some(&id) {
                    self.parents.remove(child);
                }
            }
        }
        if let Item::Node(node) = &item {
            for child in &node.children {
                // (A child has one parent, or the way up would not end.)
                if *child != ROOT && *child != id {
                    self.parents.insert(*child, id);
                }
            }
        }
        self.items.insert(id, item);
    }

    /// Whether the way up from an element ends. A page process could say otherwise, and
    /// whoever goes up from there would never come back.
    fn ends(&self, id: Id) -> bool {
        let mut at = id;
        for _ in 0..=self.parents.len() {
            match self.parents.get(&at) {
                Some(parent) => at = *parent,
                None => return true,
            }
        }
        false
    }

    fn forget_what_was_found(&mut self) {
        self.flows.get_mut().clear();
        self.grids.get_mut().clear();
        *self.reversed.get_mut() = None;
    }
}

/// Lines are looked for in elements within elements so deep.
const MOST_DEEP: u32 = 500;

/// More elements than this with other text in one go, and nobody is told what changed in each.
const MOST_TOLD: usize = 400;

/// The documents of a view.
#[derive(Default)]
pub struct Tree {
    pages: HashMap<u64, Page>,
    /// The one of the view; 0 for none.
    top: u64,
    /// The view has the focus of the window.
    active: bool,
    told_focus: Option<(u64, Id)>,
}

impl Tree {
    pub fn page(&self, page: u64) -> Option<&Page> {
        self.pages.get(&page)
    }

    pub fn node(&self, at: Ref) -> Option<(&Page, u64, &Node)> {
        let Ref::Node(number, id) = at else { return None };
        let page = self.pages.get(&number)?;
        Some((page, number, page.node(id)?))
    }

    /// The document of the view.
    pub fn top(&self) -> Option<Ref> {
        self.pages.get(&self.top)?.node(ROOT)?;
        Some(Ref::Node(self.top, ROOT))
    }

    /// The element of another page that shows this one.
    pub fn frame_of(&self, page: u64) -> Option<(u64, Id)> {
        self.pages.iter().filter(|(number, _)| **number != page).find_map(|(number, other)| {
            let holds = |item: &Item| match item {
                Item::Node(node) if node.frame.is_some_and(|frame| frame.page == page) => Some((*number, node.id)),
                _ => None,
            };
            other.items.values().find_map(holds)
        })
    }

    pub fn parent(&self, at: Ref) -> Ref {
        let Ref::Node(number, id) = at else { return Ref::Nothing };
        if id == ROOT {
            return match self.frame_of(number) {
                _ if number == self.top => Ref::View,
                Some((page, id)) => Ref::Node(page, id),
                None => Ref::Nothing,
            };
        }
        self.pages.get(&number).and_then(|page| page.parent(id)).map_or(Ref::Nothing, |parent| Ref::Node(number, parent))
    }

    pub fn children(&self, at: Ref) -> Vec<Ref> {
        if at == Ref::View {
            return self.top().into_iter().collect();
        }
        let Some((page, number, node)) = self.node(at) else { return vec![] };
        if let Some(frame) = node.frame {
            return self.framed(number, frame.page).map(|inner| Ref::Node(inner, ROOT)).into_iter().collect();
        }
        page.children(node).map(|child| Ref::Node(number, child.id)).collect()
    }

    /// The page in a frame of another, if it is there, and could be: not one that is around it.
    fn framed(&self, outer: u64, inner: u64) -> Option<u64> {
        self.pages.get(&inner)?.node(ROOT)?;
        let mut at = outer;
        for _ in 0..64 {
            if at == inner {
                return None;
            }
            if at == self.top {
                return (inner != self.top).then_some(inner);
            }
            at = self.frame_of(at)?.0;
        }
        None
    }

    /// Whether the elements above lead to the view.
    pub fn is_shown(&self, at: Ref) -> bool {
        let mut at = at;
        // (Frames in frames; and none that goes round in a ring.)
        for _ in 0..64 {
            let Ref::Node(number, _) = at else { return at == Ref::View };
            at = self.parent(Ref::Node(number, ROOT));
        }
        false
    }

    /// The element with the focus, through the frames.
    pub fn focus(&self) -> Option<(u64, Id)> {
        let mut number = self.top;
        for _ in 0..64 {
            let page = self.pages.get(&number)?;
            if page.focus == 0 {
                return None;
            }
            let inner = page.node(page.focus).and_then(|node| node.frame).and_then(|frame| self.framed(number, frame.page));
            match inner {
                Some(inner) if self.pages[&inner].focus != 0 => number = inner,
                _ => return page.node(page.focus).map(|_| (number, page.focus)),
            }
        }
        None
    }

    /// How far a page's corner is from the view's.
    fn corner(&self, number: u64) -> (f32, f32) {
        let mut corner = (0., 0.);
        let mut number = number;
        for _ in 0..64 {
            if number == self.top {
                break;
            }
            let Some((outer, id)) = self.frame_of(number) else { break };
            let page = &self.pages[&outer];
            let Some(node) = page.node(id) else { break };
            let rect = Self::scrolled(page, node.rect, node.inside);
            let frame = node.frame.unwrap_or_default();
            corner = (corner.0 + rect.x + frame.x, corner.1 + rect.y + frame.y);
            number = outer;
        }
        corner
    }

    /// The rectangle as what it is in, and what that is in, are scrolled.
    fn scrolled(page: &Page, mut rect: Rect, mut inside: Id) -> Rect {
        for _ in 0..256 {
            let Some(holder) = page.node(inside) else { break };
            if let Some((x, y)) = holder.scrolled {
                rect = rect.moved(-x, -y);
            }
            if inside == ROOT {
                break;
            }
            inside = holder.inside;
        }
        rect
    }

    /// Where a rectangle of a page as laid out is in the view, with all that is scrolled.
    pub fn in_view(&self, number: u64, rect: Rect, inside: Id) -> Rect {
        let Some(page) = self.pages.get(&number) else { return Rect::default() };
        let (x, y) = self.corner(number);
        Self::scrolled(page, rect, inside).moved(x, y)
    }

    pub fn rect(&self, at: Ref) -> Rect {
        let Some((page, number, node)) = self.node(at) else { return Rect::default() };
        if node.id == ROOT {
            let (x, y) = self.corner(number);
            return Rect::new(x, y, page.size.0, page.size.1);
        }
        self.in_view(number, node.rect, node.inside)
    }

    /// The states of an element, with those that come of where it is.
    pub fn states(&self, at: Ref) -> States {
        let Some((page, number, node)) = self.node(at) else { return States::default() };
        let mut states = node.states;
        states.add(State::Visible);
        let shows = Rect::new(0., 0., page.size.0, page.size.1);
        states.set(State::Showing, node.id == ROOT || shows.meets(&Self::scrolled(page, node.rect, node.inside)));
        if node.id == ROOT {
            states.set(State::Busy, page.loading);
        }
        states.set(State::Focused, self.active && self.focus() == Some((number, node.id)));
        states
    }

    /// The element at a point of the view.
    pub fn at_point(&self, x: f32, y: f32) -> Option<Ref> {
        fn find(tree: &Tree, at: Ref, x: f32, y: f32, depth: u32) -> Option<Ref> {
            if depth > 256 {
                return None;
            }
            let hit = tree.children(at).into_iter().rev().find_map(|child| find(tree, child, x, y, depth + 1));
            hit.or_else(|| tree.rect(at).contains(x, y).then_some(at))
        }
        find(self, self.top()?, x, y, 0)
    }

    fn focus_events(&mut self, events: &mut Vec<Event>) {
        let focus = self.focus().filter(|_| self.active);
        if focus == self.told_focus {
            return;
        }
        if let Some((page, id)) = self.told_focus {
            if self.pages.get(&page).is_some_and(|page| page.node(id).is_some()) {
                events.push(Event::state(Ref::Node(page, id), State::Focused, false));
            }
        }
        self.told_focus = focus;
        if let Some((page, id)) = focus {
            events.push(Event::state(Ref::Node(page, id), State::Focused, true));
        }
    }

    /// The view has got or lost the focus.
    pub fn set_active(&mut self, active: bool) -> Vec<Event> {
        self.active = active;
        let mut events = vec![];
        self.focus_events(&mut events);
        events
    }

    /// The document is no longer shown.
    pub fn forget(&mut self, number: u64) -> Vec<Event> {
        let mut events = vec![];
        if self.pages.contains_key(&number) {
            let (parent, root) = (self.parent(Ref::Node(number, ROOT)), Ref::Node(number, ROOT));
            if parent != Ref::Nothing {
                events.push(Event::new(parent, "ChildrenChanged", "remove", 0, 0, Val::Ref(root)));
            }
            events.push(Event::new(root, "StateChanged", "defunct", 1, 0, Val::Int(0)));
            self.pages.remove(&number);
        }
        if self.top == number {
            self.top = 0;
        }
        self.focus_events(&mut events);
        events
    }

    /// Takes in what a page sent, and says what is to be told of it.
    pub fn take(&mut self, number: u64, update: Update) -> Vec<Event> {
        let mut events = vec![];
        let new = !self.pages.contains_key(&number);
        if new && !update.whole {
            // (It begins in the middle: what it was before was forgotten.)
            return events;
        }
        if update.top && self.top != number {
            let before = std::mem::replace(&mut self.top, 0);
            if self.pages.contains_key(&before) {
                self.top = before;
                events.append(&mut self.forget(before));
            }
            self.top = number;
        }
        let mut page = self.pages.remove(&number).unwrap_or_default();
        let root = Ref::Node(number, ROOT);

        let before = if new { Before::default() } else { Before::of(&page, &update) };
        if update.whole {
            page.items.clear();
            page.parents.clear();
        }
        page.forget_what_was_found();
        let changed: Vec<Id> = update.items.iter().map(Item::id).collect();
        for item in update.items {
            page.put(item);
        }
        for id in &update.gone {
            page.items.remove(id);
            page.parents.remove(id);
        }
        // (A ring would have one of these in it.)
        if !changed.iter().all(|id| page.ends(*id)) {
            page.items.clear();
            page.parents.clear();
        }
        let (was_loading, selection) = (page.loading, page.selection);
        page.focus = update.focus;
        page.selection = update.selection;
        page.loading = update.loading;
        page.address = update.address;
        page.title = update.title;
        page.kind = update.kind;
        page.size = update.size;

        if !new {
            before.compare(number, &page, &changed, &update.gone, &mut events);
        }
        let (loading, moved) = (page.loading, page.selection != selection);
        self.pages.insert(number, page);
        if !self.is_shown(root) {
            // (Nobody can come to it: it is in no frame yet.)
            return vec![];
        }
        if new {
            events.push(Event::new(self.parent(root), "ChildrenChanged", "add", 0, 0, Val::Ref(root)));
            events.push(Event::state(root, State::Busy, true));
        }
        if !loading && (new || was_loading) {
            events.push(Event::state(root, State::Busy, false));
            events.push(Event { group: "Document", ..Event::new(root, "LoadComplete", "", 0, 0, Val::Int(0)) });
        } else if loading && !was_loading && !new {
            events.push(Event::state(root, State::Busy, true));
        }
        self.focus_events(&mut events);
        if moved {
            self.caret_events(number, selection, &mut events);
        }
        events
    }

    fn caret_events(&self, number: u64, before: Option<Selection>, events: &mut Vec<Event>) {
        let page = &self.pages[&number];
        let Some((holder, offset)) = page.selection.and_then(|selection| page.offset_of(selection.focus)) else { return };
        let at = Ref::Node(number, holder);
        if before.map(|before| before.focus) != page.selection.map(|selection| selection.focus) {
            events.push(Event::new(at, "TextCaretMoved", "", offset as i32, 0, Val::Int(0)));
        }
        let selects = |selection: Option<Selection>| selection.is_some_and(|selection| selection.anchor != selection.focus);
        if selects(before) || selects(page.selection) {
            events.push(Event::new(at, "TextSelectionChanged", "", 0, 0, Val::Int(0)));
        }
    }
}

/// What a document was before a change, as far as that is told of.
#[derive(Default)]
struct Before {
    nodes: HashMap<Id, Node>,
    flows: HashMap<Id, Arc<Flow>>,
}

impl Before {
    fn of(page: &Page, update: &Update) -> Before {
        let mut before = Before::default();
        let mut changed_text = vec![];
        for item in &update.items {
            if let Some(old) = page.node(item.id()) {
                before.nodes.insert(old.id, old.clone());
                changed_text.push(old.id);
            } else if let Some(parent) = page.text(item.id()).and_then(|_| page.parent(item.id())) {
                changed_text.push(parent);
            }
        }
        changed_text.sort_unstable();
        changed_text.dedup();
        if changed_text.len() <= MOST_TOLD {
            before.flows = changed_text.into_iter().filter_map(|id| Some((id, page.flow(id)?))).collect();
        }
        before
    }

    fn compare(&self, number: u64, page: &Page, changed: &[Id], gone: &[Id], events: &mut Vec<Event>) {
        for id in gone {
            // (Those that hung on something that is gone as well go with it.)
            if self.nodes.values().any(|parent| parent.children.contains(id)) {
                events.push(Event::new(Ref::Node(number, *id), "StateChanged", "defunct", 1, 0, Val::Int(0)));
            }
        }
        for id in changed {
            let (Some(old), Some(new)) = (self.nodes.get(id), page.node(*id)) else { continue };
            self.compare_nodes(number, page, old, new, events);
        }
        let mut alerts = vec![];
        let mut told: Vec<_> = self.flows.iter().collect();
        told.sort_unstable_by_key(|(id, _)| **id);
        for (id, old) in told {
            let Some(new) = page.flow(*id) else { continue };
            let Some((at, less, more)) = difference(&old.marks(), &new.marks()) else { continue };
            let node = Ref::Node(number, *id);
            if less > 0 {
                events.push(Event::new(node, "TextChanged", "delete", at as i32, less as i32, Val::Text(old.part(at, at + less))));
            }
            if more > 0 {
                events.push(Event::new(node, "TextChanged", "insert", at as i32, more as i32, Val::Text(new.part(at, at + more))));
                alerts.extend(page.alert_around(*id));
            }
        }
        // (By this it is known that an alert has something to say: Firefox tells that it shows,
        // each time.)
        alerts.extend(changed.iter().filter(|id| !self.nodes.contains_key(id) && page.alert_around(**id) == Some(**id)));
        alerts.sort_unstable();
        alerts.dedup();
        events.extend(alerts.into_iter().map(|id| Event::state(Ref::Node(number, id), State::Showing, true)));
    }

    fn compare_nodes(&self, number: u64, page: &Page, old: &Node, new: &Node, events: &mut Vec<Event>) {
        let at = Ref::Node(number, new.id);
        if old.role != new.role {
            events.push(Event::new(at, "PropertyChange", "accessible-role", 0, 0, Val::Uint(new.role as u32)));
        }
        if old.name != new.name {
            events.push(Event::new(at, "PropertyChange", "accessible-name", 0, 0, Val::Text(new.name.clone())));
        }
        if old.description != new.description {
            events.push(Event::new(at, "PropertyChange", "accessible-description", 0, 0, Val::Text(new.description.clone())));
        }
        for (state, _) in STATE_NAMES {
            if old.states.has(state) != new.states.has(state) {
                events.push(Event::state(at, state, new.states.has(state)));
            }
        }
        if old.states.has(State::Selected) != new.states.has(State::Selected) {
            // (What it is selected in is told as well, once.)
            let mut holder = page.parent(new.id);
            while let Some(node) = holder.and_then(|id| page.node(id)) {
                if crate::answer::is_selection(node) {
                    let event = Event::new(Ref::Node(number, node.id), "SelectionChanged", "", 0, 0, Val::Int(0));
                    if !events.contains(&event) {
                        events.push(event);
                    }
                    break;
                }
                holder = page.parent(node.id);
            }
        }
        let text = |node: &Node| node.attributes.iter().find(|(name, _)| name == "valuetext").map(|(_, value)| value.clone());
        if old.value.map(|value| value.now) != new.value.map(|value| value.now) || (new.no_text && text(old) != text(new)) {
            events.push(Event::new(at, "PropertyChange", "accessible-value", 0, 0, Val::Double(new.value.map_or(0., |value| value.now))));
        }
        if old.children != new.children {
            let elements = |ids: &[Id]| ids.iter().filter(|id| page.text(**id).is_none()).copied().collect::<Vec<_>>();
            let (before, after) = (elements(&old.children), elements(&new.children));
            if before.len() + after.len() <= MOST_TOLD * 2 {
                for (index, id) in before.iter().enumerate().filter(|(_, id)| !after.contains(id)) {
                    // (A text that is gone is no element that was.)
                    if self.flows.get(&old.id).is_some_and(|flow| flow.start_of_child(*id).is_none()) {
                        continue;
                    }
                    events.push(Event::new(at, "ChildrenChanged", "remove", index as i32, 0, Val::Ref(Ref::Node(number, *id))));
                }
                for (index, id) in after.iter().enumerate().filter(|(_, id)| !before.contains(id)) {
                    events.push(Event::new(at, "ChildrenChanged", "add", index as i32, 0, Val::Ref(Ref::Node(number, *id))));
                }
            }
        }
        if old.attributes != new.attributes {
            for (name, value) in new.attributes.iter().filter(|pair| !old.attributes.contains(pair)) {
                events.push(Event::new(at, "AttributesChanged", name.clone(), 0, 0, Val::Text(value.clone())));
            }
        }
    }
}

impl Page {
    /// The alert an item is in, or that it is.
    fn alert_around(&self, id: Id) -> Option<Id> {
        let is_alert = |id: &Id| self.node(*id).is_some_and(|node| node.role == Role::Notification);
        std::iter::successors(Some(id), |id| self.parent(*id)).find(is_alert)
    }

    /// Whether one element is in another (or it itself).
    pub fn holds(&self, ancestor: Id, id: Id) -> bool {
        self.is_in(id, ancestor)
    }
}
