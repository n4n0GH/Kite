//! The calls of AT-SPI, answered from a [`Tree`].

use std::sync::Arc;

use crate::page::{Action, Do, Id, Node, Place, Rect, Relation, Role, Selection, State, Text, ROOT};
use crate::table::{Cell, Grid};
use crate::text::{Flow, Unit, What};
use crate::tree::{Page, Ref, Tree, Val};

/// Where the view is, in the pixels Qt counts in.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub in_window: (f32, f32),
    pub on_screen: (f32, f32),
    /// How many of those a pixel of CSS is.
    pub scale: f32,
}

impl Default for View {
    fn default() -> Self {
        View { in_window: (0., 0.), on_screen: (0., 0.), scale: 1. }
    }
}

/// What came with a call.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Int(i32),
    Uint(u32),
    Bool(bool),
    Double(f64),
    Text(String),
    Rule(Box<Rule>),
    /// a((so)i(so)ib)
    Selections(Vec<(Ref, i32, Ref, i32)>),
}

/// AT-SPI's match rule: which elements are looked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub states: Vec<i32>,
    pub all_states: i32,
    pub attributes: Vec<(String, String)>,
    pub all_attributes: i32,
    pub roles: Vec<i32>,
    pub all_roles: i32,
    pub interfaces: Vec<String>,
    pub all_interfaces: i32,
    pub invert: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub values: Vec<Val>,
    /// To be done in a page.
    pub doing: Option<(u64, Do)>,
}

impl Answer {
    fn done(page: u64, what: Do) -> Answer {
        Answer { values: vec![Val::Bool(true)], doing: Some((page, what)) }
    }
}

impl From<Val> for Answer {
    fn from(value: Val) -> Self {
        Answer { values: vec![value], doing: None }
    }
}

impl<const N: usize> From<[Val; N]> for Answer {
    fn from(values: [Val; N]) -> Self {
        Answer { values: values.into(), doing: None }
    }
}

const PREFIX: &str = "org.a11y.atspi.";

fn is_table(node: &Node) -> bool {
    matches!(node.role, Role::Table | Role::TreeTable)
}

fn is_cell(node: &Node) -> bool {
    matches!(node.role, Role::TableCell | Role::ColumnHeader | Role::RowHeader)
}

/// Whether some of what is in it can be selected.
pub fn is_selection(node: &Node) -> bool {
    matches!(node.role, Role::ListBox | Role::Tree | Role::TreeTable | Role::PageTabList) || (is_table(node) && node.states.has(State::Focusable))
}

/// The interfaces of an element, without the prefix.
pub fn interfaces(node: &Node, page: &Page) -> Vec<&'static str> {
    let mut found = vec!["Accessible", "Component", "Collection"];
    let mut add = |has: bool, name| {
        if has {
            found.push(name);
        }
    };
    add(node.id != ROOT, "Hyperlink");
    add(!node.no_text, "Text");
    add(!node.no_text, "Hypertext");
    add(node.states.has(State::Editable) && !node.no_text, "EditableText");
    add(node.action.is_some(), "Action");
    add(node.value.is_some(), "Value");
    add(is_selection(node), "Selection");
    add(is_table(node), "Table");
    add(is_cell(node) && page.table_around(node.id).is_some(), "TableCell");
    add(node.role == Role::Image && node.no_text, "Image");
    add(node.id == ROOT, "Document");
    found
}

/// One call, being answered.
struct Call<'a> {
    tree: &'a Tree,
    view: &'a View,
    page: &'a Page,
    number: u64,
    node: &'a Node,
    args: &'a [Arg],
}

/// Answers a call of AT-SPI for an element of a page, or says that there is none such.
pub fn answer(tree: &Tree, at: Ref, interface: &str, member: &str, args: &[Arg], view: &View) -> Option<Answer> {
    let (page, number, node) = tree.node(at)?;
    let text = |index: usize| match args.get(index) {
        Some(Arg::Text(text)) => Some(text.as_str()),
        _ => None,
    };
    if interface == "org.freedesktop.DBus.Properties" {
        let of = text(0)?.strip_prefix(PREFIX)?;
        let call = Call { tree, view, page, number, node, args: args.get(2..).unwrap_or_default() };
        if of != "Application" && !interfaces(node, page).contains(&of) {
            return None;
        }
        return match member {
            "Get" => Some(Val::Any(Box::new(call.property(of, text(1)?)?)).into()),
            "GetAll" => {
                let names = properties(of).iter();
                Some(Val::Properties(names.filter_map(|name| Some((*name, call.property(of, name)?))).collect()).into())
            }
            "Set" => call.set(of, text(1)?),
            _ => None,
        };
    }
    let interface = interface.strip_prefix(PREFIX)?;
    if !interfaces(node, page).contains(&interface) {
        return None;
    }
    let call = Call { tree, view, page, number, node, args };
    match interface {
        "Accessible" => call.accessible(member),
        "Component" => call.component(member),
        "Collection" => call.collection(member),
        "Text" => call.text(member),
        "EditableText" => call.editable(member),
        "Hypertext" => call.hypertext(member),
        "Hyperlink" => call.hyperlink(member),
        "Action" => call.action(member),
        "Selection" => call.selection(member),
        "Table" => call.table(member),
        "TableCell" => call.cell(member),
        "Image" => call.image(member),
        "Document" => call.document(member),
        _ => None,
    }
}

fn properties(interface: &str) -> &'static [&'static str] {
    match interface {
        "Accessible" => &["Name", "Description", "Parent", "ChildCount", "Locale", "AccessibleId", "HelpText"],
        "Text" => &["CharacterCount", "CaretOffset"],
        "Hyperlink" => &["NAnchors", "StartIndex", "EndIndex"],
        "Action" => &["NActions"],
        "Value" => &["MinimumValue", "MaximumValue", "MinimumIncrement", "CurrentValue", "Text"],
        "Selection" => &["NSelectedChildren"],
        "Table" => &["NRows", "NColumns", "Caption", "Summary", "NSelectedRows", "NSelectedColumns"],
        "TableCell" => &["ColumnSpan", "Position", "RowSpan", "Table"],
        "Image" => &["ImageDescription", "ImageLocale"],
        "Document" => &["CurrentPageNumber", "PageCount"],
        _ => &[],
    }
}

impl<'a> Call<'a> {
    fn int(&self, index: usize) -> Option<i32> {
        match self.args.get(index)? {
            Arg::Int(value) => Some(*value),
            Arg::Uint(value) => i32::try_from(*value).ok(),
            _ => None,
        }
    }

    /// Which of several is asked for.
    fn index(&self, index: usize) -> Option<usize> {
        self.int(index)?.try_into().ok()
    }

    fn string(&self, index: usize) -> Option<&'a str> {
        match self.args.get(index)? {
            Arg::Text(text) => Some(text),
            _ => None,
        }
    }

    fn own(&self) -> Ref {
        Ref::Node(self.number, self.node.id)
    }

    fn at(&self, id: Id) -> Ref {
        Ref::Node(self.number, id)
    }

    fn flow(&self) -> Arc<Flow> {
        self.page.flow(self.node.id).unwrap_or_default()
    }

    /// An offset as a call gives it: before the beginning is what -1 stands for, the end.
    fn offset(&self, index: usize, flow: &Flow) -> Option<usize> {
        Some(usize::try_from(self.int(index)?).unwrap_or(flow.len()).min(flow.len()))
    }

    fn attribute(&self, name: &str) -> Option<&'a str> {
        self.node.attributes.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str())
    }

    fn grid(&self) -> Option<(&'a Node, Arc<Grid>)> {
        let table = self.page.table_around(self.node.id)?;
        Some((table, self.page.grid(table.id)?))
    }

    fn cell_here(&self) -> Option<(&'a Node, Arc<Grid>, Cell)> {
        let (table, grid) = self.grid()?;
        let cell = *grid.cell(self.node.id)?;
        Some((table, grid, cell))
    }

    fn index_in_parent(&self, at: Ref) -> i32 {
        let parent = self.tree.parent(at);
        self.tree.children(parent).iter().position(|child| *child == at).map_or(-1, |index| index as i32)
    }

    // ---- properties ----

    fn property(&self, interface: &str, name: &str) -> Option<Val> {
        let int = |value: usize| Val::Int(value as i32);
        Some(match (interface, name) {
            ("Accessible", "Name") => Val::Text(self.name()),
            ("Accessible", "Description") => Val::Text(self.node.description.clone()),
            ("Accessible", "Parent") => Val::Ref(self.tree.parent(self.own())),
            ("Accessible", "ChildCount") => int(self.tree.children(self.own()).len()),
            ("Accessible", "Locale") => Val::Text(self.node.language.clone()),
            ("Accessible", "AccessibleId") => Val::Text(self.attribute("id").unwrap_or_default().to_owned()),
            ("Accessible", "HelpText") => Val::Text(String::new()),
            ("Text", "CharacterCount") => int(self.flow().len()),
            ("Text", "CaretOffset") => Val::Int(self.page.caret_in(self.node.id).map_or(-1, |offset| offset as i32)),
            ("Hyperlink", "NAnchors") => Val::Short(1),
            ("Hyperlink", "StartIndex") => Val::Int(self.offset_in_parent()?),
            ("Hyperlink", "EndIndex") => Val::Int(self.offset_in_parent()? + 1),
            ("Action", "NActions") => int(self.node.action.iter().len()),
            ("Value", _) => {
                let value = self.node.value?;
                match name {
                    "MinimumValue" => Val::Double(value.min),
                    "MaximumValue" => Val::Double(value.max),
                    "MinimumIncrement" => Val::Double(value.step),
                    "CurrentValue" => Val::Double(value.now),
                    "Text" => Val::Text(self.attribute("valuetext").unwrap_or_default().to_owned()),
                    _ => return None,
                }
            }
            ("Selection", "NSelectedChildren") => int(self.selected().len()),
            ("Table", "NRows") => Val::Int(self.grid()?.1.rows as i32),
            ("Table", "NColumns") => Val::Int(self.grid()?.1.columns as i32),
            ("Table", "Caption") => {
                Val::Ref(self.page.children(self.node).find(|child| child.role == Role::Caption).map_or(Ref::Nothing, |caption| self.at(caption.id)))
            }
            ("Table", "Summary") => Val::Ref(Ref::Nothing),
            ("Table", "NSelectedRows") => int(self.selected_lines(true)?.len()),
            ("Table", "NSelectedColumns") => int(self.selected_lines(false)?.len()),
            ("TableCell", "ColumnSpan") => Val::Int(self.cell_here()?.2.columns as i32),
            ("TableCell", "RowSpan") => Val::Int(self.cell_here()?.2.rows as i32),
            ("TableCell", "Position") => {
                let cell = self.cell_here()?.2;
                Val::Two(cell.row as i32, cell.column as i32)
            }
            ("TableCell", "Table") => Val::Ref(self.at(self.grid()?.0.id)),
            ("Image", "ImageDescription") => Val::Text(self.node.name.clone()),
            ("Image", "ImageLocale") => Val::Text(self.node.language.clone()),
            ("Document", "CurrentPageNumber" | "PageCount") => Val::Int(-1),
            _ => return None,
        })
    }

    fn set(&self, interface: &str, name: &str) -> Option<Answer> {
        match (interface, name, self.args.first()?) {
            ("Value", "CurrentValue", Arg::Double(to)) if self.node.value?.settable => {
                Some(Answer { values: vec![], doing: Some((self.number, Do::SetValue(self.node.id, *to))) })
            }
            _ => None,
        }
    }

    // ---- Accessible ----

    fn accessible(&self, member: &str) -> Option<Answer> {
        Some(match member {
            "GetChildAtIndex" => Val::Ref(self.index(0).and_then(|index| self.tree.children(self.own()).get(index).copied()).unwrap_or(Ref::Nothing)).into(),
            "GetChildren" => Val::Refs(self.tree.children(self.own())).into(),
            "GetIndexInParent" => Val::Int(self.index_in_parent(self.own())).into(),
            "GetRelationSet" => Val::Relations(self.relations()).into(),
            "GetRole" => Val::Uint(self.role() as u32).into(),
            "GetRoleName" | "GetLocalizedRoleName" => Val::Text(self.role().name().to_owned()).into(),
            "GetState" => {
                let states = self.tree.states(self.own()).0;
                Val::Uints(vec![states as u32, (states >> 32) as u32]).into()
            }
            "GetAttributes" => Val::Pairs(self.attributes()).into(),
            "GetApplication" => Val::Ref(Ref::Program).into(),
            "GetInterfaces" => Val::Strings(interfaces(self.node, self.page).iter().map(|name| format!("{PREFIX}{name}")).collect()).into(),
            _ => return None,
        })
    }

    fn role(&self) -> Role {
        self.node.role
    }

    fn relations(&self) -> Vec<(u32, Vec<Ref>)> {
        let mut found: Vec<_> =
            self.page.relations(self.node.id).into_iter().map(|(relation, ids)| (relation as u32, ids.into_iter().map(|id| self.at(id)).collect())).collect();
        if self.node.id == ROOT {
            found.push((Relation::NodeChildOf as u32, vec![self.tree.parent(self.own())]));
        }
        found
    }

    /// A document in a frame goes by what the frame is called, one without a title by its
    /// address.
    fn name(&self) -> String {
        if self.node.id != ROOT {
            return self.node.name.clone();
        }
        let frame = match self.tree.parent(self.own()) {
            Ref::Node(page, id) => self.tree.page(page).and_then(|page| page.node(id)).map(|frame| frame.name.clone()),
            _ => None,
        };
        let own = || if self.node.name.is_empty() { self.page.address.clone() } else { self.node.name.clone() };
        frame.filter(|name| !name.is_empty()).unwrap_or_else(own)
    }

    fn attributes(&self) -> Vec<(String, String)> {
        let mut found = self.node.attributes.clone();
        // (Which are numbers of nodes, for the table.)
        found.retain(|(name, _)| name != "headers");
        // (By this a screen reader knows how a page is to be read. The older versions of Orca
        // know only of Firefox's and Chromium's.)
        found.push(("toolkit".into(), "Gecko".into()));
        if is_cell(self.node) {
            if let Some(index) = self.grid().and_then(|(_, grid)| grid.index(self.node.id)) {
                found.push(("table-cell-index".into(), index.to_string()));
            }
        }
        found
    }

    // ---- Component ----

    /// From the view's pixels to those a call asks for (AT-SPI's CoordType).
    fn corner(&self, kind: i32) -> (f32, f32) {
        match kind {
            0 => self.view.on_screen,
            // (To the corner of the parent.)
            2 => {
                let parent = self.tree.rect(self.tree.parent(self.own()));
                (-parent.x * self.view.scale, -parent.y * self.view.scale)
            }
            _ => self.view.in_window,
        }
    }

    fn outward(&self, rect: Rect, kind: i32) -> (i32, i32, i32, i32) {
        let ((x, y), scale) = (self.corner(kind), self.view.scale);
        let (left, top) = ((rect.x * scale + x).floor(), (rect.y * scale + y).floor());
        let (right, bottom) = (((rect.x + rect.width) * scale + x).ceil(), ((rect.y + rect.height) * scale + y).ceil());
        (left as i32, top as i32, (right - left) as i32, (bottom - top) as i32)
    }

    /// The point a call gives, in the view's CSS pixels.
    fn inward(&self, x: usize, y: usize, kind: i32) -> Option<(f32, f32)> {
        let (corner, scale) = (self.corner(kind), self.view.scale);
        // (The middle of the pixel.)
        Some(((self.int(x)? as f32 + 0.5 - corner.0) / scale, (self.int(y)? as f32 + 0.5 - corner.1) / scale))
    }

    fn component(&self, member: &str) -> Option<Answer> {
        let extents = |kind| self.outward(self.tree.rect(self.own()), kind);
        Some(match member {
            "Contains" => {
                let (x, y) = self.inward(0, 1, self.int(2)?)?;
                Val::Bool(self.tree.rect(self.own()).contains(x, y)).into()
            }
            "GetAccessibleAtPoint" => {
                let (x, y) = self.inward(0, 1, self.int(2)?)?;
                Val::Ref(self.tree.at_point(x, y).unwrap_or(Ref::Nothing)).into()
            }
            "GetExtents" => {
                let (x, y, width, height) = extents(self.int(0)?);
                Val::Rect(x, y, width, height).into()
            }
            "GetPosition" => {
                let (x, y, ..) = extents(self.int(0)?);
                [Val::Int(x), Val::Int(y)].into()
            }
            "GetSize" => {
                let (.., width, height) = extents(1);
                [Val::Int(width), Val::Int(height)].into()
            }
            // (ATSPI_LAYER_WIDGET)
            "GetLayer" => Val::Uint(3).into(),
            "GetMDIZOrder" => Val::Short(-1).into(),
            "GetAlpha" => Val::Double(1.).into(),
            "GrabFocus" if self.node.states.has(State::Focusable) => Answer::done(self.number, Do::Focus(self.node.id)),
            "ScrollTo" => Answer::done(self.number, Do::Show(self.node.id, self.int(0)? as u32)),
            // (To the top of the page: nobody asks for another point.)
            "ScrollToPoint" => Answer::done(self.number, Do::Show(self.node.id, 0)),
            "GrabFocus" | "SetExtents" | "SetPosition" | "SetSize" => Val::Bool(false).into(),
            _ => return None,
        })
    }

    // ---- Collection ----

    fn collection(&self, member: &str) -> Option<Answer> {
        if member == "GetActiveDescendant" {
            let focus = self.tree.focus().filter(|(page, id)| *page == self.number && self.page.holds(self.node.id, *id));
            return Some(Val::Ref(focus.map_or(Ref::Nothing, |(page, id)| Ref::Node(page, id))).into());
        }
        let Some(Arg::Rule(rule)) = self.args.first().filter(|_| member == "GetMatches") else { return None };
        let (order, most) = (self.int(1)?, self.index(2).filter(|most| *most > 0).unwrap_or(usize::MAX));
        let backwards = matches!(order, 4..=6);
        let mut found = vec![];
        let mut next: Vec<Ref> = self.tree.children(self.own()).into_iter().rev().collect();
        while let Some(at) = next.pop() {
            if found.len() >= most && !backwards {
                break;
            }
            if self.matches(rule, at) {
                found.push(at);
            }
            next.extend(self.tree.children(at).into_iter().rev());
        }
        if backwards {
            found.reverse();
        }
        found.truncate(most);
        Some(Val::Refs(found).into())
    }

    fn matches(&self, rule: &Rule, at: Ref) -> bool {
        let Some((page, _, node)) = self.tree.node(at) else { return false };
        // (AT-SPI's match types: all, any or none of what is asked for, or nothing at all.)
        fn fits(kind: i32, asked: &mut dyn Iterator<Item = bool>) -> bool {
            let mut asked = asked.peekable();
            match kind {
                1 | 0 => asked.all(|has| has),
                2 => asked.peek().is_none() || asked.any(|has| has),
                3 => !asked.any(|has| has),
                _ => true,
            }
        }
        fn bits(words: &[i32]) -> impl Iterator<Item = u32> + '_ {
            words.iter().enumerate().flat_map(|(index, word)| (0..32).filter(move |bit| *word as u32 & (1 << bit) != 0).map(move |bit| index as u32 * 32 + bit))
        }
        let states = if rule.states.iter().any(|word| *word != 0) { self.tree.states(at).0 } else { 0 };
        // (An element has one role: any of them, unless none is wanted.)
        let roles = if rule.all_roles == 3 { 3 } else { 2 };
        let fit = fits(roles, &mut bits(&rule.roles).map(|role| node.role as u32 == role))
            && fits(rule.all_states, &mut bits(&rule.states).map(|state| states.checked_shr(state).unwrap_or(0) & 1 != 0))
            && fits(
                rule.all_attributes,
                &mut rule.attributes.iter().flat_map(|(name, values)| {
                    let own = node.attributes.iter().find(|(known, _)| known == name).map(|(_, value)| value.as_str());
                    values_of(values).into_iter().map(move |value| own == Some(value.as_str()))
                }),
            )
            && fits(rule.all_interfaces, &mut {
                let own = if rule.interfaces.is_empty() { vec![] } else { interfaces(node, page) };
                rule.interfaces.iter().map(move |name| own.iter().any(|known| known.eq_ignore_ascii_case(name.strip_prefix(PREFIX).unwrap_or(name))))
            });
        fit != rule.invert
    }

    // ---- Text ----

    /// Where characters are, in the view.
    fn rects(&self, flow: &Flow, start: usize, end: usize) -> Vec<Rect> {
        let mut rects = vec![];
        for piece in flow.pieces.iter().filter(|piece| piece.start < end && piece.start + piece.len > start) {
            match piece.what {
                What::Text(id) => {
                    let Some(text) = self.page.text(id) else { continue };
                    let found = text.characters(start.saturating_sub(piece.start), (end - piece.start).min(piece.len));
                    rects.extend(found.into_iter().map(|rect| self.tree.in_view(self.number, rect, text.inside)));
                }
                What::Child(id, _) => rects.push(self.tree.rect(self.at(id))),
            }
        }
        rects
    }

    /// Where the caret would be at an offset: for the end of the text too.
    fn caret_rect(&self, flow: &Flow, offset: usize) -> Rect {
        if let Some(rect) = self.rects(flow, offset, offset + 1).first() {
            return *rect;
        }
        let last = flow.pieces.iter().rfind(|piece| piece.len > 0);
        match last.map(|piece| (piece.what, piece.len)) {
            Some((What::Text(id), len)) => self.page.text(id).map(|text| self.tree.in_view(self.number, text.character(len), text.inside)).unwrap_or_default(),
            Some((What::Child(id, _), _)) => {
                let rect = self.tree.rect(self.at(id));
                Rect { x: rect.x + rect.width, width: 0., ..rect }
            }
            None => Rect { width: 0., ..self.tree.rect(self.own()) },
        }
    }

    fn text(&self, member: &str) -> Option<Answer> {
        let flow = self.flow();
        let unit = |start: usize, end: usize| Answer::from([Val::Text(flow.part(start, end)), Val::Int(start as i32), Val::Int(end as i32)]);
        let four = |(x, y, width, height): (i32, i32, i32, i32)| Answer::from([Val::Int(x), Val::Int(y), Val::Int(width), Val::Int(height)]);
        Some(match member {
            "GetText" => Val::Text(flow.part(self.offset(0, &flow)?, self.offset(1, &flow)?)).into(),
            "GetStringAtOffset" => {
                let (start, end) = flow.unit_at(self.offset(0, &flow)?, Unit::of(self.int(1)? as u32)?);
                unit(start, end)
            }
            "GetTextAtOffset" | "GetTextBeforeOffset" | "GetTextAfterOffset" => {
                // (The older way to ask: AT-SPI's TextBoundaryType.)
                let kind = match self.int(1)? {
                    0 => Unit::Character,
                    1 | 2 => Unit::Word,
                    3 | 4 => Unit::Sentence,
                    _ => Unit::Line,
                };
                let (start, end) = flow.unit_at(self.offset(0, &flow)?, kind);
                let (start, end) = match member {
                    "GetTextBeforeOffset" if start == 0 => (0, 0),
                    "GetTextBeforeOffset" => flow.unit_at(start - 1, kind),
                    "GetTextAfterOffset" if end >= flow.len() => (flow.len(), flow.len()),
                    "GetTextAfterOffset" => flow.unit_at(end, kind),
                    _ => (start, end),
                };
                unit(start, end)
            }
            "GetCharacterAtOffset" => Val::Int(flow.chars.get(self.index(0)?).map_or(0, |char| *char as i32)).into(),
            "GetAttributeRun" | "GetAttributes" => {
                let (attributes, start, end) = self.look(&flow, self.offset(0, &flow)?);
                [Val::Pairs(attributes), Val::Int(start as i32), Val::Int(end as i32)].into()
            }
            "GetAttributeValue" => {
                let (attributes, ..) = self.look(&flow, self.offset(0, &flow)?);
                Val::Text(attributes.into_iter().find(|(name, _)| self.string(1) == Some(name)).map(|(_, value)| value).unwrap_or_default()).into()
            }
            "GetDefaultAttributes" | "GetDefaultAttributeSet" => Val::Pairs(vec![]).into(),
            "GetCharacterExtents" => four(self.outward(self.caret_rect(&flow, self.offset(0, &flow)?), self.int(1)?)),
            "GetRangeExtents" => {
                let rects = self.rects(&flow, self.offset(0, &flow)?, self.offset(1, &flow)?);
                let mut all = rects.into_iter().fold(Rect::default(), Rect::around);
                // (Lettering is a trifle lower than its line now and then: that is not to look
                // as if it were cut off.)
                let own = self.tree.rect(self.own());
                if (0. ..1.).contains(&(all.y + all.height - own.y - own.height)) {
                    all.height = own.y + own.height - all.y;
                }
                four(self.outward(all, self.int(2)?))
            }
            "GetOffsetAtPoint" => {
                let (x, y) = self.inward(0, 1, self.int(2)?)?;
                let hit = flow.pieces.iter().find(|piece| self.rects(&flow, piece.start, piece.start + piece.len).iter().any(|rect| rect.contains(x, y)));
                let offset = hit
                    .and_then(|piece| (piece.start..piece.start + piece.len).find(|at| self.rects(&flow, *at, at + 1).iter().any(|rect| rect.contains(x, y))));
                Val::Int(offset.map_or(-1, |offset| offset as i32)).into()
            }
            "GetBoundedRanges" => {
                let kind = self.int(4)?;
                let ((left, top), scale) = (self.inward(0, 1, kind)?, self.view.scale);
                let area = Rect::new(left, top, self.int(2)? as f32 / scale, self.int(3)? as f32 / scale);
                let inside = |at: usize| self.rects(&flow, at, at + 1).iter().any(|rect| rect.meets(&area));
                let mut ranges: Vec<(usize, usize)> = vec![];
                for at in (0..flow.len()).filter(|at| inside(*at)) {
                    match ranges.last_mut() {
                        Some(last) if last.1 == at => last.1 += 1,
                        _ => ranges.push((at, at + 1)),
                    }
                }
                Val::Ranges(ranges.into_iter().map(|(start, end)| (start as i32, end as i32, flow.part(start, end), String::new())).collect()).into()
            }
            "GetNSelections" => Val::Int(self.page.selected_in(self.node.id).iter().len() as i32).into(),
            "GetSelection" => {
                let selected = self.page.selected_in(self.node.id).filter(|_| self.int(0) == Some(0));
                let (start, end) = selected.map_or((-1, -1), |(start, end)| (start as i32, end as i32));
                [Val::Int(start), Val::Int(end)].into()
            }
            "SetCaretOffset" => {
                let place = self.place(self.offset(0, &flow)?)?;
                Answer::done(self.number, Do::Select(Selection { anchor: place, focus: place }))
            }
            "AddSelection" | "SetSelection" => {
                let first = usize::from(member == "SetSelection");
                let (anchor, focus) = (self.place(self.offset(first, &flow)?)?, self.place(self.offset(first + 1, &flow)?)?);
                Answer::done(self.number, Do::Select(Selection { anchor, focus }))
            }
            "RemoveSelection" => match self.page.selection.filter(|_| self.page.selected_in(self.node.id).is_some()) {
                Some(selection) => Answer::done(self.number, Do::Select(Selection { anchor: selection.focus, ..selection })),
                None => Val::Bool(false).into(),
            },
            "ScrollSubstringTo" | "ScrollSubstringToPoint" => {
                let (start, end) = (self.place(self.offset(0, &flow)?)?, self.place(self.offset(1, &flow)?)?);
                let kind = if member == "ScrollSubstringTo" { self.int(2)? as u32 } else { 0 };
                Answer::done(self.number, Do::ShowText(start, end, kind))
            }
            _ => return None,
        })
    }

    fn place(&self, offset: usize) -> Option<Place> {
        self.page.place_of(self.node.id, offset)
    }

    /// How the text at an offset looks, and from where to where it looks so.
    fn look(&self, flow: &Flow, offset: usize) -> (Vec<(String, String)>, usize, usize) {
        let own = |piece: &crate::text::Piece| match piece.what {
            What::Text(id) => self.page.text(id),
            What::Child(..) => None,
        };
        let Some(index) = flow.pieces.iter().position(|piece| offset >= piece.start && offset < piece.start + piece.len).or(flow.pieces.len().checked_sub(1))
        else {
            return (vec![], 0, 0);
        };
        let piece = &flow.pieces[index];
        let Some(text) = own(piece) else { return (vec![], piece.start, piece.start + piece.len) };
        let (mut start, mut end) = (piece.start, piece.start + piece.len);
        let mut attributes = describe(text);
        let within = offset.saturating_sub(piece.start) as u32;
        if let Some((from, to)) = text.wrong.iter().find(|(from, to)| (*from..*to).contains(&within)) {
            attributes.push(("invalid".into(), "spelling".into()));
            return (attributes, start + *from as usize, start + *to as usize);
        }
        for (from, to) in &text.wrong {
            if *to <= within {
                start = start.max(piece.start + *to as usize);
            } else {
                end = end.min(piece.start + *from as usize);
            }
        }
        // (Texts beside it that look the same.)
        let same = |piece: &&crate::text::Piece| own(piece).is_some_and(|other| other.look == text.look && other.wrong.is_empty());
        if text.wrong.is_empty() {
            start = flow.pieces[..index].iter().rev().take_while(same).last().map_or(start, |first| first.start);
            end = flow.pieces[index + 1..].iter().take_while(same).last().map_or(end, |last| last.start + last.len);
        }
        (attributes, start, end)
    }

    // ---- EditableText ----

    fn editable(&self, member: &str) -> Option<Answer> {
        let flow = self.flow();
        let replace = |from: usize, to: usize, text: &str| {
            Some(Answer::done(self.number, Do::Replace { from: self.place(from)?, to: self.place(to)?, text: text.to_owned() }))
        };
        match member {
            "SetTextContents" => replace(0, flow.len(), self.string(0)?),
            "InsertText" => {
                let (at, text) = (self.offset(0, &flow)?, self.string(1)?);
                // (The length is in bytes with some callers and in characters with others.)
                replace(at, at, text)
            }
            "DeleteText" => replace(self.offset(0, &flow)?, self.offset(1, &flow)?, ""),
            "CopyText" | "CutText" | "PasteText" => Some(Val::Bool(false).into()),
            _ => None,
        }
    }

    // ---- Hypertext and Hyperlink ----

    fn hypertext(&self, member: &str) -> Option<Answer> {
        let flow = self.flow();
        Some(match member {
            "GetNLinks" => Val::Int(flow.children().count() as i32).into(),
            "GetLink" => Val::Ref(self.index(0).and_then(|index| flow.children().nth(index)).map_or(Ref::Nothing, |(id, _)| Ref::Link(self.number, id))).into(),
            "GetLinkIndex" => {
                let offset = self.index(0);
                Val::Int(flow.children().position(|(_, at)| Some(at) == offset).map_or(-1, |index| index as i32)).into()
            }
            _ => return None,
        })
    }

    fn offset_in_parent(&self) -> Option<i32> {
        let parent = self.page.parent(self.node.id)?;
        Some(self.page.flow(parent).and_then(|flow| flow.start_of_child(self.node.id)).map_or(-1, |offset| offset as i32))
    }

    fn hyperlink(&self, member: &str) -> Option<Answer> {
        Some(match member {
            "GetObject" => Val::Ref(self.own()).into(),
            "GetURI" => Val::Text(self.node.link.clone().unwrap_or_default()).into(),
            "IsValid" => Val::Bool(true).into(),
            _ => return None,
        })
    }

    // ---- Action ----

    fn action(&self, member: &str) -> Option<Answer> {
        let action = self.node.action?;
        let name = action.name().to_owned();
        let known = self.int(0) == Some(0);
        Some(match member {
            "GetActions" => Val::Actions(vec![(name, String::new(), self.keys())]).into(),
            "GetName" | "GetLocalizedName" if known => Val::Text(name).into(),
            "GetDescription" if known => Val::Text(String::new()).into(),
            "GetKeyBinding" if known => Val::Text(self.keys()).into(),
            "GetName" | "GetLocalizedName" | "GetDescription" | "GetKeyBinding" => Val::Text(String::new()).into(),
            "DoAction" if known => match action {
                Action::Activate => Answer::done(self.number, Do::Focus(self.node.id)),
                _ => Answer::done(self.number, Do::Act(self.node.id)),
            },
            "DoAction" => Val::Bool(false).into(),
            _ => return None,
        })
    }

    fn keys(&self) -> String {
        self.attribute("keyshortcuts").unwrap_or_default().to_owned()
    }

    // ---- Selection ----

    /// What can be selected in it, and what is.
    fn selectable(&self) -> Vec<&'a Node> {
        self.page.below(self.node).filter(|node| node.states.has(State::Selectable)).collect()
    }

    fn selected(&self) -> Vec<&'a Node> {
        self.page.below(self.node).filter(|node| node.states.has(State::Selected)).collect()
    }

    fn selection(&self, member: &str) -> Option<Answer> {
        let of = |nodes: Vec<&'a Node>| self.index(0).and_then(|index| nodes.get(index).copied());
        let child = || self.index(0).and_then(|index| self.page.children(self.node).nth(index));
        let toggle = |node: Option<&Node>, on: bool| match node.filter(|node| node.states.has(State::Selected) != on) {
            Some(node) => Answer::done(self.number, Do::Act(node.id)),
            None => Val::Bool(node.is_some()).into(),
        };
        Some(match member {
            "GetSelectedChild" => Val::Ref(of(self.selected()).map_or(Ref::Nothing, |node| self.at(node.id))).into(),
            "IsChildSelected" => Val::Bool(child().is_some_and(|node| node.states.has(State::Selected))).into(),
            "SelectChild" => toggle(child().filter(|node| node.states.has(State::Selectable)).or_else(|| of(self.selectable())), true),
            "DeselectChild" => toggle(child(), false),
            "DeselectSelectedChild" => toggle(of(self.selected()), false),
            "SelectAll" | "ClearSelection" => Val::Bool(false).into(),
            _ => return None,
        })
    }

    // ---- Table and TableCell ----

    /// The rows, or columns, all of whose cells are selected.
    fn selected_lines(&self, rows: bool) -> Option<Vec<i32>> {
        let (_, grid) = self.grid()?;
        let selected = |id: Id| {
            self.page.node(id).is_some_and(|cell| {
                cell.states.has(State::Selected) || self.page.parent(id).and_then(|row| self.page.node(row)).is_some_and(|row| row.states.has(State::Selected))
            })
        };
        let (lines, others) = if rows { (grid.rows, grid.columns) } else { (grid.columns, grid.rows) };
        let whole = |line: &u32| {
            let mut cells = (0..others).filter_map(|other| if rows { grid.at(*line, other) } else { grid.at(other, *line) }).peekable();
            cells.peek().is_some() && cells.all(|cell| selected(cell.id))
        };
        // (Most tables have nothing to select.)
        let any = self.page.below(self.node).any(|node| node.states.has(State::Selected));
        Some(if any { (0..lines).filter(whole).map(|line| line as i32).collect() } else { vec![] })
    }

    fn table(&self, member: &str) -> Option<Answer> {
        let grid = self.page.grid(self.node.id)?;
        let at = |row: Option<usize>, column: Option<usize>| grid.at(row? as u32, column? as u32);
        let cell = || at(self.index(0), self.index(1));
        let nth = || self.index(0).and_then(|index| grid.cells.get(index));
        let int = |value: Option<u32>, none: i32| Answer::from(Val::Int(value.map_or(none, |value| value as i32)));
        let selected = |id: Id| self.page.node(id).is_some_and(|node| node.states.has(State::Selected));
        let header =
            |cell: Option<&Cell>, is: fn(&Cell) -> bool| Answer::from(Val::Ref(cell.filter(|cell| is(cell)).map_or(Ref::Nothing, |cell| self.at(cell.id))));
        let named = |cell: Option<&Cell>, is: fn(&Cell) -> bool| {
            Answer::from(Val::Text(cell.filter(|cell| is(cell)).and_then(|cell| self.page.node(cell.id)).map(|node| node.name.clone()).unwrap_or_default()))
        };
        Some(match member {
            "GetAccessibleAt" => Val::Ref(cell().map_or(Ref::Nothing, |cell| self.at(cell.id))).into(),
            "GetIndexAt" => int(cell().and_then(|cell| grid.index(cell.id)).map(|index| index as u32), -1),
            "GetRowAtIndex" => int(nth().map(|cell| cell.row), -1),
            "GetColumnAtIndex" => int(nth().map(|cell| cell.column), -1),
            "GetRowExtentAt" => int(cell().map(|cell| cell.rows), 0),
            "GetColumnExtentAt" => int(cell().map(|cell| cell.columns), 0),
            "GetRowHeader" => header(at(self.index(0), Some(0)), |cell| cell.row_header),
            "GetColumnHeader" => header(at(Some(0), self.index(0)), |cell| cell.column_header),
            "GetRowDescription" => named(at(self.index(0), Some(0)), |cell| cell.row_header),
            "GetColumnDescription" => named(at(Some(0), self.index(0)), |cell| cell.column_header),
            "GetSelectedRows" => Val::Ints(self.selected_lines(true)?).into(),
            "GetSelectedColumns" => Val::Ints(self.selected_lines(false)?).into(),
            "IsRowSelected" => Val::Bool(self.selected_lines(true)?.contains(&self.int(0)?)).into(),
            "IsColumnSelected" => Val::Bool(self.selected_lines(false)?.contains(&self.int(0)?)).into(),
            "IsSelected" => Val::Bool(cell().is_some_and(|cell| selected(cell.id))).into(),
            "GetRowColumnExtentsAtIndex" => match nth() {
                Some(cell) => [
                    Val::Bool(true),
                    Val::Int(cell.row as i32),
                    Val::Int(cell.column as i32),
                    Val::Int(cell.rows as i32),
                    Val::Int(cell.columns as i32),
                    Val::Bool(selected(cell.id)),
                ]
                .into(),
                None => [Val::Bool(false), Val::Int(0), Val::Int(0), Val::Int(0), Val::Int(0), Val::Bool(false)].into(),
            },
            "AddRowSelection" | "AddColumnSelection" | "RemoveRowSelection" | "RemoveColumnSelection" => Val::Bool(false).into(),
            _ => return None,
        })
    }

    fn cell(&self, member: &str) -> Option<Answer> {
        let (_, grid, cell) = self.cell_here()?;
        // (Those the page names itself, by `headers`, before what the place of the cell says.)
        let named: Vec<&Node> =
            self.attribute("headers").into_iter().flat_map(|ids| ids.split(',')).filter_map(|id| self.page.node(id.parse().ok()?)).collect();
        let headers = |found: Vec<Id>, role: Role| {
            let own: Vec<Id> = named.iter().filter(|node| (node.role == Role::RowHeader) == (role == Role::RowHeader)).map(|node| node.id).collect();
            Answer::from(Val::Refs(if named.is_empty() { found } else { own }.into_iter().map(|id| self.at(id)).collect()))
        };
        Some(match member {
            "GetRowHeaderCells" => headers(grid.row_headers(&cell), Role::RowHeader),
            "GetColumnHeaderCells" => headers(grid.column_headers(&cell), Role::ColumnHeader),
            "GetRowColumnSpan" => [Val::Int(cell.row as i32), Val::Int(cell.column as i32), Val::Int(cell.rows as i32), Val::Int(cell.columns as i32)].into(),
            _ => return None,
        })
    }

    // ---- Image and Document ----

    fn image(&self, member: &str) -> Option<Answer> {
        let extents = |kind| self.outward(self.tree.rect(self.own()), kind);
        Some(match member {
            "GetImageExtents" => {
                let (x, y, width, height) = extents(self.int(0)?);
                Val::Rect(x, y, width, height).into()
            }
            "GetImagePosition" => {
                let (x, y, ..) = extents(self.int(0)?);
                [Val::Int(x), Val::Int(y)].into()
            }
            "GetImageSize" => {
                let (.., width, height) = extents(1);
                [Val::Int(width), Val::Int(height)].into()
            }
            _ => return None,
        })
    }

    fn document(&self, member: &str) -> Option<Answer> {
        let attributes = || {
            let pairs = [("DocURL", &self.page.address), ("DocType", &self.page.kind), ("MimeType", &self.page.kind), ("Title", &self.page.title)];
            pairs.map(|(name, value)| (name.to_owned(), value.clone())).to_vec()
        };
        Some(match member {
            "GetLocale" => Val::Text(self.node.language.clone()).into(),
            "GetAttributes" => Val::Pairs(attributes()).into(),
            "GetAttributeValue" => {
                let name = self.string(0)?;
                Val::Text(attributes().into_iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value).unwrap_or_default()).into()
            }
            "GetTextSelections" => {
                let place = |place| self.page.offset_of(place).map(|(id, offset)| (self.at(id), offset as i32));
                let selection = self.page.selection.filter(|selection| selection.anchor != selection.focus);
                let found = selection.and_then(|selection| {
                    let (anchor, focus) = (place(selection.anchor)?, place(selection.focus)?);
                    Some((anchor.0, anchor.1, focus.0, focus.1, false))
                });
                Val::Selections(found.into_iter().collect()).into()
            }
            "SetTextSelections" => {
                let Some(Arg::Selections(asked)) = self.args.first() else { return None };
                let place = |at: Ref, offset: i32| match at {
                    Ref::Node(number, id) if number == self.number => self.page.place_of(id, usize::try_from(offset).unwrap_or(usize::MAX)),
                    _ => None,
                };
                match asked.first().and_then(|(from, start, to, end)| Some(Selection { anchor: place(*from, *start)?, focus: place(*to, *end)? })) {
                    Some(selection) => Answer::done(self.number, Do::Select(selection)),
                    None => Val::Bool(false).into(),
                }
            }
            _ => return None,
        })
    }
}

/// The values of an attribute in a match rule: "one:two", with `\:` for a colon.
fn values_of(joined: &str) -> Vec<String> {
    let (mut values, mut escaped) = (vec![String::new()], false);
    for char in joined.chars() {
        match char {
            '\\' if !escaped => escaped = true,
            ':' if !escaped => values.push(String::new()),
            _ => {
                escaped = false;
                values.last_mut().expect("never empty").push(char);
            }
        }
    }
    values
}

/// How a text looks, in the names Firefox and Chromium have for it.
fn describe(text: &Text) -> Vec<(String, String)> {
    let look = &text.look;
    let color = |[r, g, b]: [u8; 3]| format!("{r},{g},{b}");
    let mut found = vec![
        ("family-name", look.family.clone()),
        // (Points.)
        ("size", format!("{}", (look.size * 0.75).round())),
        ("weight", look.weight.to_string()),
        ("font-style", if look.italic { "italic" } else { "normal" }.to_owned()),
        ("fg-color", color(look.color)),
        ("bg-color", color(look.background)),
    ];
    if look.underline {
        found.push(("text-underline-style", "solid".to_owned()));
    }
    if look.strike {
        found.push(("text-line-through-style", "solid".to_owned()));
    }
    if !look.language.is_empty() {
        found.push(("language", look.language.clone()));
    }
    if look.generated {
        found.push(("auto-generated", "true".to_owned()));
    }
    found.into_iter().map(|(name, value)| (name.to_owned(), value)).collect()
}
