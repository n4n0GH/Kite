//! What a page sends.

use serde::{Deserialize, Serialize};

/// An element or a text of a document: a number that is its own for as long as it is there.
/// [`ROOT`] is the document itself, 0 is nothing.
pub type Id = u32;

/// The document itself.
pub const ROOT: Id = 1;

/// Pixels of CSS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect { x, y, width, height }
    }

    pub fn moved(self, x: f32, y: f32) -> Self {
        Rect { x: self.x + x, y: self.y + y, ..self }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    /// The rectangle around both; one that is empty counts only where there is nothing else.
    pub fn around(self, other: Rect) -> Rect {
        if self.width <= 0. && self.height <= 0. {
            return other;
        }
        if other.width <= 0. && other.height <= 0. {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect { x, y, width: (self.x + self.width).max(other.x + other.width) - x, height: (self.y + self.height).max(other.y + other.height) - y }
    }

    pub fn meets(&self, other: &Rect) -> bool {
        self.x < other.x + other.width && other.x < self.x + self.width && self.y < other.y + other.height && other.y < self.y + self.height
    }
}

macro_rules! roles {
    ($($(#[$about:meta])* $name:ident = $number:literal $text:literal,)*) => {
        /// AT-SPI's roles, by its numbers.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[repr(u32)]
        pub enum Role {
            $($(#[$about])* $name = $number,)*
        }

        impl Role {
            /// As AT-SPI writes it.
            pub fn name(self) -> &'static str {
                match self {
                    $(Role::$name => $text,)*
                }
            }
        }
    };
}

roles! {
    Alert = 2 "alert",
    Canvas = 6 "canvas",
    CheckBox = 7 "check box",
    CheckMenuItem = 8 "check menu item",
    ColumnHeader = 10 "column header",
    ComboBox = 11 "combo box",
    DateEditor = 12 "date editor",
    Dialog = 16 "dialog",
    Image = 27 "image",
    InternalFrame = 28 "internal frame",
    Label = 29 "label",
    List = 31 "list",
    ListItem = 32 "list item",
    Menu = 33 "menu",
    MenuBar = 34 "menu bar",
    MenuItem = 35 "menu item",
    PageTab = 37 "page tab",
    PageTabList = 38 "page tab list",
    Panel = 39 "panel",
    PasswordText = 40 "password text",
    ProgressBar = 42 "progress bar",
    Button = 43 "button",
    RadioButton = 44 "radio button",
    RadioMenuItem = 45 "radio menu item",
    RowHeader = 47 "row header",
    ScrollBar = 48 "scroll bar",
    ScrollPane = 49 "scroll pane",
    Separator = 50 "separator",
    Slider = 51 "slider",
    SpinButton = 52 "spin button",
    StatusBar = 54 "status bar",
    Table = 55 "table",
    TableCell = 56 "table cell",
    ToggleButton = 62 "toggle button",
    ToolBar = 63 "tool bar",
    ToolTip = 64 "tool tip",
    Tree = 65 "tree",
    TreeTable = 66 "tree table",
    Footer = 72 "footer",
    Paragraph = 73 "paragraph",
    Embedded = 78 "embedded",
    Entry = 79 "entry",
    Caption = 81 "caption",
    DocumentFrame = 82 "document frame",
    Heading = 83 "heading",
    #[default]
    Section = 85 "section",
    Form = 87 "form",
    Link = 88 "link",
    TableRow = 90 "table row",
    TreeItem = 91 "tree item",
    DocumentWeb = 95 "document web",
    Comment = 97 "comment",
    ListBox = 98 "list box",
    Grouping = 99 "grouping",
    Notification = 101 "notification",
    LevelBar = 103 "level bar",
    BlockQuote = 105 "block quote",
    Audio = 106 "audio",
    Video = 107 "video",
    Article = 109 "article",
    Landmark = 110 "landmark",
    Log = 111 "log",
    Marquee = 112 "marquee",
    Math = 113 "math",
    Timer = 115 "timer",
    Static = 116 "static",
    MathFraction = 117 "math fraction",
    MathRoot = 118 "math root",
    Subscript = 119 "subscript",
    Superscript = 120 "superscript",
    DescriptionTerm = 122 "description term",
    DescriptionValue = 123 "description value",
    ContentDeletion = 125 "content deletion",
    ContentInsertion = 126 "content insertion",
    Mark = 127 "mark",
    Suggestion = 128 "suggestion",
}

/// AT-SPI's states, by its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum State {
    Active = 1,
    Busy = 3,
    Checked = 4,
    Editable = 7,
    Enabled = 8,
    Expandable = 9,
    Expanded = 10,
    Focusable = 11,
    Focused = 12,
    Horizontal = 14,
    Modal = 16,
    MultiLine = 17,
    Multiselectable = 18,
    Opaque = 19,
    Pressed = 20,
    Selectable = 22,
    Selected = 23,
    Sensitive = 24,
    Showing = 25,
    SingleLine = 26,
    Vertical = 29,
    Visible = 30,
    Indeterminate = 32,
    Required = 33,
    InvalidEntry = 36,
    SupportsAutocompletion = 37,
    SelectableText = 38,
    IsDefault = 39,
    Visited = 40,
    Checkable = 41,
    HasPopup = 42,
    ReadOnly = 43,
}

/// All states, with the names their events have.
pub const STATE_NAMES: [(State, &str); 32] = [
    (State::Active, "active"),
    (State::Busy, "busy"),
    (State::Checked, "checked"),
    (State::Editable, "editable"),
    (State::Enabled, "enabled"),
    (State::Expandable, "expandable"),
    (State::Expanded, "expanded"),
    (State::Focusable, "focusable"),
    (State::Focused, "focused"),
    (State::Horizontal, "horizontal"),
    (State::Modal, "modal"),
    (State::MultiLine, "multi-line"),
    (State::Multiselectable, "multiselectable"),
    (State::Opaque, "opaque"),
    (State::Pressed, "pressed"),
    (State::Selectable, "selectable"),
    (State::Selected, "selected"),
    (State::Sensitive, "sensitive"),
    (State::Showing, "showing"),
    (State::SingleLine, "single-line"),
    (State::Vertical, "vertical"),
    (State::Visible, "visible"),
    (State::Indeterminate, "indeterminate"),
    (State::Required, "required"),
    (State::InvalidEntry, "invalid-entry"),
    (State::SupportsAutocompletion, "supports-autocompletion"),
    (State::SelectableText, "selectable-text"),
    (State::IsDefault, "is-default"),
    (State::Visited, "visited"),
    (State::Checkable, "checkable"),
    (State::HasPopup, "has-popup"),
    (State::ReadOnly, "read-only"),
];

/// A set of [`State`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct States(pub u64);

impl States {
    pub fn has(self, state: State) -> bool {
        self.0 & (1 << state as u8) != 0
    }

    pub fn add(&mut self, state: State) {
        self.0 |= 1 << state as u8;
    }

    pub fn set(&mut self, state: State, on: bool) {
        if on {
            self.add(state);
        } else {
            self.0 &= !(1 << state as u8);
        }
    }

    pub fn of(states: &[State]) -> States {
        let mut set = States::default();
        for state in states {
            set.add(*state);
        }
        set
    }
}

/// What one element is to others, by AT-SPI's numbers. A page sends the ones it says itself;
/// their opposites are found in the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u32)]
pub enum Relation {
    LabelFor = 1,
    LabelledBy = 2,
    ControllerFor = 3,
    ControlledBy = 4,
    MemberOf = 5,
    NodeChildOf = 7,
    NodeParentOf = 8,
    FlowsTo = 10,
    FlowsFrom = 11,
    DescriptionFor = 17,
    DescribedBy = 18,
    Details = 19,
    DetailsFor = 20,
    ErrorMessage = 21,
    ErrorFor = 22,
}

impl Relation {
    pub fn opposite(self) -> Option<Relation> {
        use Relation::*;
        Some(match self {
            LabelFor => LabelledBy,
            LabelledBy => LabelFor,
            ControllerFor => ControlledBy,
            ControlledBy => ControllerFor,
            MemberOf => return None,
            NodeChildOf => NodeParentOf,
            NodeParentOf => NodeChildOf,
            FlowsTo => FlowsFrom,
            FlowsFrom => FlowsTo,
            DescriptionFor => DescribedBy,
            DescribedBy => DescriptionFor,
            Details => DetailsFor,
            DetailsFor => Details,
            ErrorMessage => ErrorFor,
            ErrorFor => ErrorMessage,
        })
    }
}

/// What can be done with an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Press,
    Jump,
    Click,
    ClickAncestor,
    Activate,
    Check,
    Uncheck,
    Cycle,
    Select,
    Open,
    Close,
    Expand,
    Collapse,
    Switch,
    Sort,
}

impl Action {
    /// (The names Firefox gives them.)
    pub fn name(self) -> &'static str {
        match self {
            Action::Press => "press",
            Action::Jump => "jump",
            Action::Click => "click",
            Action::ClickAncestor => "clickAncestor",
            Action::Activate => "activate",
            Action::Check => "check",
            Action::Uncheck => "uncheck",
            Action::Cycle => "cycle",
            Action::Select => "select",
            Action::Open => "open",
            Action::Close => "close",
            Action::Expand => "expand",
            Action::Collapse => "collapse",
            Action::Switch => "switch",
            Action::Sort => "sort",
        }
    }
}

/// The value of a slider, a progress bar, a number field …
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Value {
    pub now: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    /// Whether it can be set.
    pub settable: bool,
}

/// A frame: the document in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub page: u64,
    /// How far its corner is from the element's.
    pub x: f32,
    pub y: f32,
}

/// How an element goes with the text around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lines {
    /// It has lines of its own, and what follows begins another.
    #[default]
    Block,
    /// It is in a line, as one thing: an image, a button.
    Whole,
    /// Its text is part of the lines around it: a link.
    Inline,
}

/// An element that is told of.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: Id,
    pub role: Role,
    pub states: States,
    pub name: String,
    pub description: String,
    pub children: Vec<Id>,
    /// Where it is in the page as laid out, with nothing in it scrolled.
    pub rect: Rect,
    /// The box it is scrolled with: [`ROOT`] for what goes with the page, 0 for what stays.
    pub inside: Id,
    /// How far what is in it is scrolled.
    pub scrolled: Option<(f32, f32)>,
    pub lines: Lines,
    /// For one that is in a line and has no text: a line begins with it.
    pub starts_line: bool,
    /// What it holds is no text: a slider, a check box, an image.
    pub no_text: bool,
    pub attributes: Vec<(String, String)>,
    pub relations: Vec<(Relation, Vec<Id>)>,
    pub action: Option<Action>,
    pub value: Option<Value>,
    pub frame: Option<Frame>,
    /// Where a link leads.
    pub link: Option<String>,
    /// Of a table's cell: over how many rows and columns it goes.
    pub span: Option<(u32, u32)>,
    /// Of a picture: its size.
    pub picture: Option<(u32, u32)>,
    pub language: String,
}

/// How a text looks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub family: String,
    /// Pixels.
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    pub color: [u8; 3],
    pub background: [u8; 3],
    pub underline: bool,
    pub strike: bool,
    /// The page did not write it: a list's bullet, `::before`.
    pub generated: bool,
    pub language: String,
}

/// A stretch of a text in one line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// The first character of the text in it.
    pub start: u32,
    pub rect: Rect,
    /// A line begins with it.
    pub starts_line: bool,
    pub right_to_left: bool,
    /// How wide each character is, in 64ths of a pixel. (With fewer than there are, the rest
    /// have no width.)
    pub widths: Vec<u16>,
}

/// Text in an element.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub id: Id,
    /// As it is shown: white space put together, `text-transform` done.
    pub text: String,
    pub lines: Vec<Line>,
    /// As [`Node::inside`].
    pub inside: Id,
    pub look: Look,
    /// Misspelled words: from which character to which.
    pub wrong: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Item {
    Node(Box<Node>),
    Text(Box<Text>),
}

impl Item {
    pub fn id(&self) -> Id {
        match self {
            Item::Node(node) => node.id,
            Item::Text(text) => text.id,
        }
    }
}

/// A place in a document: before this character of a [`Text`], or before this child of a
/// [`Node`] (as [`Node::children`] has them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub at: Id,
    pub offset: u32,
}

/// What is selected, or the caret where both are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub anchor: Place,
    pub focus: Place,
}

/// What has changed in a document since the last time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Update {
    /// This is all there is, not only what changed.
    pub whole: bool,
    /// It is the page of the view, not one in a frame.
    pub top: bool,
    pub items: Vec<Item>,
    /// What is no longer there.
    pub gone: Vec<Id>,
    /// What has the focus; [`ROOT`] for the document as such. 0: nothing in this document (a
    /// frame may have it).
    pub focus: Id,
    pub selection: Option<Selection>,
    pub loading: bool,
    pub address: String,
    pub title: String,
    /// "text/html".
    pub kind: String,
    /// The part of the page that shows.
    pub size: (f32, f32),
}

/// What assistive technology has done in a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Do {
    Act(Id),
    Focus(Id),
    /// Selects from one place to the other, or puts the caret there.
    Select(Selection),
    /// Puts text in the place of these characters of a field or of what can be edited.
    Replace {
        from: Place,
        to: Place,
        text: String,
    },
    SetValue(Id, f64),
    /// So that it shows; where, as AT-SPI's scroll types have it.
    Show(Id, u32),
    /// The same for characters of a text.
    ShowText(Place, Place, u32),
}
