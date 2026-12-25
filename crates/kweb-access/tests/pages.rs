//! Documents as a page sends them, and what is answered of them and told of their changes.

use kweb_access::answer::{answer, Answer, Arg, Rule, View};
use kweb_access::page::{Action, Do, Frame, Line, Lines, Place, Selection, States, Value, ROOT};
use kweb_access::{Id, Item, Node, Rect, Ref, Relation, Role, State, Text, Tree, Update, Val};

fn node(id: Id, role: Role, children: &[Id]) -> Node {
    Node { id, role, children: children.to_vec(), inside: ROOT, rect: Rect::new(0., id as f32 * 100., 200., 20.), ..Default::default() }
}

fn text(id: Id, text: &str) -> Item {
    let widths = vec![640; text.chars().count()];
    let line = Line { start: 0, rect: Rect::new(0., id as f32 * 100., widths.len() as f32 * 10., 20.), starts_line: true, right_to_left: false, widths };
    Item::Text(Box::new(Text { id, text: text.into(), lines: vec![line], inside: ROOT, ..Default::default() }))
}

fn whole(items: Vec<Item>) -> Update {
    Update {
        whole: true,
        top: true,
        items,
        focus: ROOT,
        size: (800., 600.),
        address: "https://example.org/".into(),
        title: "Title".into(),
        ..Default::default()
    }
}

fn item(node: Node) -> Item {
    Item::Node(Box::new(node))
}

/// `<h1>One</h1><p>Two <a>link</a> end</p>`
fn page() -> Update {
    let mut link =
        Node { lines: Lines::Inline, action: Some(Action::Jump), link: Some("https://example.org/a".into()), name: "link".into(), ..node(5, Role::Link, &[6]) };
    link.states = States::of(&[State::Focusable]);
    let heading = Node { attributes: vec![("level".into(), "1".into())], name: "One".into(), ..node(2, Role::Heading, &[3]) };
    whole(vec![
        item(node(ROOT, Role::DocumentWeb, &[2, 4])),
        item(heading),
        text(3, "One"),
        item(node(4, Role::Paragraph, &[7, 5, 8])),
        text(7, "Two "),
        item(link),
        text(6, "link"),
        text(8, " end"),
    ])
}

const PAGE: u64 = 7;

fn at(id: Id) -> Ref {
    Ref::Node(PAGE, id)
}

fn ask(tree: &Tree, id: Id, interface: &str, member: &str, args: &[Arg]) -> Option<Answer> {
    answer(tree, at(id), &format!("org.a11y.atspi.{interface}"), member, args, &View::default())
}

fn one(tree: &Tree, id: Id, interface: &str, member: &str, args: &[Arg]) -> Val {
    ask(tree, id, interface, member, args).unwrap_or_else(|| panic!("{interface}.{member}")).values.remove(0)
}

fn property(tree: &Tree, id: Id, interface: &str, name: &str) -> Option<Val> {
    let args = [Arg::Text(format!("org.a11y.atspi.{interface}")), Arg::Text(name.into())];
    match answer(tree, at(id), "org.freedesktop.DBus.Properties", "Get", &args, &View::default())?.values.remove(0) {
        Val::Any(value) => Some(*value),
        other => panic!("{other:?}"),
    }
}

fn told(events: &[kweb_access::Event]) -> Vec<String> {
    events.iter().map(|event| format!("{} {} {:?} {} {}", event.name, event.detail, event.at, event.one, event.two)).collect()
}

fn loaded() -> Tree {
    let mut tree = Tree::default();
    tree.take(PAGE, page());
    tree
}

#[test]
fn texts_and_links() {
    let tree = loaded();
    assert_eq!(one(&tree, 4, "Text", "GetText", &[Arg::Int(0), Arg::Int(-1)]), Val::Text("Two \u{fffc} end".into()));
    assert_eq!(property(&tree, 4, "Text", "CharacterCount"), Some(Val::Int(9)));
    assert_eq!(property(&tree, 5, "Hyperlink", "StartIndex"), Some(Val::Int(4)));
    assert_eq!(property(&tree, ROOT, "Hyperlink", "StartIndex"), None);
    assert_eq!(one(&tree, 4, "Hypertext", "GetLinkIndex", &[Arg::Int(4)]), Val::Int(0));
    assert_eq!(one(&tree, 5, "Hyperlink", "GetURI", &[Arg::Int(0)]), Val::Text("https://example.org/a".into()));
    let extents = ask(&tree, 4, "Text", "GetCharacterExtents", &[Arg::Int(1), Arg::Uint(1)]).unwrap();
    assert_eq!(extents.values, [Val::Int(10), Val::Int(700), Val::Int(10), Val::Int(20)]);
    assert_eq!(ask(&tree, 5, "Action", "DoAction", &[Arg::Int(0)]).unwrap().doing, Some((PAGE, Do::Act(5))));
    assert_eq!(ask(&tree, 5, "Component", "GrabFocus", &[]).unwrap().doing, Some((PAGE, Do::Focus(5))));
    assert_eq!(ask(&tree, 4, "Component", "GrabFocus", &[]).unwrap().doing, None);
}

/// Every call there is, with sense and nonsense for what comes with it: nothing may panic.
#[test]
fn nonsense() {
    let mut tree = loaded();
    tree.take(
        PAGE,
        Update { whole: false, items: vec![item(Node { value: Some(Value::default()), no_text: true, ..node(8, Role::Slider, &[99, 3]) })], ..page() },
    );
    let interfaces = [
        "Accessible",
        "Component",
        "Collection",
        "Text",
        "EditableText",
        "Hypertext",
        "Hyperlink",
        "Action",
        "Value",
        "Selection",
        "Table",
        "TableCell",
        "Image",
        "Document",
    ];
    let source = include_str!("../src/answer.rs");
    let words: Vec<&str> = source.split('"').skip(1).step_by(2).filter(|word| word.starts_with(char::is_uppercase)).collect();
    assert!(words.len() > 100);
    for interface in interfaces {
        for member in &words {
            for id in [0, ROOT, 2, 3, 4, 5, 6, 8, 99] {
                for number in [i32::MIN, -1, 0, 1, 4, 100, i32::MAX] {
                    let ints = vec![Arg::Int(number); 7];
                    ask(&tree, id, interface, member, &ints);
                    ask(&tree, id, interface, member, &[Arg::Int(0), Arg::Uint(number as u32), Arg::Int(number)]);
                    ask(&tree, id, interface, member, &[Arg::Rule(Box::default()), Arg::Uint(1), Arg::Int(number), Arg::Bool(true)]);
                }
                ask(&tree, id, interface, member, &[]);
                ask(&tree, id, interface, member, &[Arg::Text("x".into()), Arg::Text("Name".into())]);
                property(&tree, id, interface, member);
            }
        }
    }
}

#[test]
fn looked_for() {
    let tree = loaded();
    let roles = |role: Role| {
        let mut words = vec![0; 5];
        words[role as usize / 32] = 1 << (role as u32 % 32);
        words
    };
    let find = |rule: Rule, order| one(&tree, ROOT, "Collection", "GetMatches", &[Arg::Rule(Box::new(rule)), Arg::Uint(order), Arg::Int(0), Arg::Bool(true)]);
    assert_eq!(find(Rule { roles: roles(Role::Heading), all_roles: 1, ..Default::default() }, 1), Val::Refs(vec![at(2)]));
    assert_eq!(
        find(Rule { roles: roles(Role::Heading), all_roles: 1, attributes: vec![("level".into(), "2:3".into())], all_attributes: 2, ..Default::default() }, 1),
        Val::Refs(vec![])
    );
    assert_eq!(
        find(Rule { roles: roles(Role::Heading), all_roles: 1, attributes: vec![("level".into(), "2:1".into())], all_attributes: 2, ..Default::default() }, 1),
        Val::Refs(vec![at(2)])
    );
    assert_eq!(find(Rule { roles: roles(Role::Heading), all_roles: 3, ..Default::default() }, 4), Val::Refs(vec![at(5), at(4)]));
    assert_eq!(find(Rule { states: vec![1 << State::Focusable as u32, 0], all_states: 1, ..Default::default() }, 1), Val::Refs(vec![at(5)]));
}

#[test]
fn loading() {
    let mut tree = Tree::default();
    let events = tree.take(PAGE, Update { loading: true, ..page() });
    assert_eq!(told(&events), ["ChildrenChanged add View 0 0", "StateChanged busy Node(7, 1) 1 0"]);
    let events = tree.take(PAGE, Update { whole: false, items: vec![], ..page() });
    assert_eq!(told(&events), ["StateChanged busy Node(7, 1) 0 0", "LoadComplete  Node(7, 1) 0 0"]);
    assert_eq!(told(&tree.set_active(true)), ["StateChanged focused Node(7, 1) 1 0"]);
    // Another page in its place.
    let events = tree.take(8, page());
    assert_eq!(told(&events)[..2], ["ChildrenChanged remove View 0 0", "StateChanged defunct Node(7, 1) 1 0"]);
    assert_eq!(told(&events).last().unwrap(), "StateChanged focused Node(8, 1) 1 0");
    assert!(tree.page(PAGE).is_none());
}

#[test]
fn changes() {
    let mut tree = loaded();
    let mut change = |items, gone: &[Id]| told(&tree.take(PAGE, Update { whole: false, items, gone: gone.to_vec(), ..page() }));
    assert_eq!(change(vec![text(7, "Two and ")], &[]), ["TextChanged insert Node(7, 4) 4 4"]);
    assert_eq!(
        change(vec![item(node(4, Role::Paragraph, &[7, 8]))], &[5, 6]),
        ["StateChanged defunct Node(7, 5) 1 0", "ChildrenChanged remove Node(7, 4) 0 0", "TextChanged delete Node(7, 4) 8 1"]
    );
    let more = Node { states: States::of(&[State::Checked]), ..node(9, Role::CheckBox, &[]) };
    assert_eq!(
        change(vec![item(node(4, Role::Paragraph, &[7, 9, 8])), item(more.clone())], &[]),
        ["ChildrenChanged add Node(7, 4) 0 0", "TextChanged insert Node(7, 4) 8 1"]
    );
    assert_eq!(
        change(vec![item(Node { states: States::default(), name: "New".into(), ..more })], &[]),
        ["PropertyChange accessible-name Node(7, 9) 0 0", "StateChanged checked Node(7, 9) 0 0"]
    );
}

#[test]
fn carets_and_selections() {
    let mut tree = loaded();
    let select = |anchor, focus| Update { whole: false, items: vec![], selection: Some(Selection { anchor, focus }), ..page() };
    let caret = Place { at: 8, offset: 2 };
    assert_eq!(told(&tree.take(PAGE, select(caret, caret))), ["TextCaretMoved  Node(7, 4) 7 0"]);
    assert_eq!(property(&tree, 4, "Text", "CaretOffset"), Some(Val::Int(7)));
    assert_eq!(property(&tree, ROOT, "Text", "CaretOffset"), Some(Val::Int(1)));
    assert_eq!(property(&tree, 5, "Text", "CaretOffset"), Some(Val::Int(-1)));
    // From the heading into the link.
    assert_eq!(told(&tree.take(PAGE, select(Place { at: 3, offset: 1 }, Place { at: 6, offset: 2 }))).len(), 2);
    let selected = |id| ask(&tree, id, "Text", "GetSelection", &[Arg::Int(0)]).unwrap().values;
    assert_eq!(selected(2), [Val::Int(1), Val::Int(3)]);
    assert_eq!(selected(ROOT), [Val::Int(0), Val::Int(2)]);
    assert_eq!(selected(4), [Val::Int(0), Val::Int(5)]);
    assert_eq!(selected(5), [Val::Int(0), Val::Int(2)]);
    assert_eq!(
        ask(&tree, 4, "Text", "SetCaretOffset", &[Arg::Int(4)]).unwrap().doing,
        Some((PAGE, Do::Select(Selection { anchor: Place { at: 7, offset: 4 }, focus: Place { at: 7, offset: 4 } })))
    );
    assert_eq!(one(&tree, ROOT, "Document", "GetTextSelections", &[]), Val::Selections(vec![(at(2), 1, at(5), 2, false)]));
}

#[test]
fn frames() {
    let mut tree = Tree::default();
    let frame =
        Node { frame: Some(Frame { page: 8, x: 2., y: 3. }), no_text: true, states: States::of(&[State::Focusable]), ..node(2, Role::InternalFrame, &[]) };
    let root = Node { scrolled: Some((0., 50.)), ..node(ROOT, Role::DocumentWeb, &[2]) };
    // (The inner one first: it is told of when it has its place.)
    assert!(tree.take(8, Update { top: false, ..page() }).is_empty());
    tree.take(PAGE, Update { focus: 2, ..whole(vec![item(root), item(frame)]) });
    assert_eq!(tree.children(at(2)), [Ref::Node(8, ROOT)]);
    assert_eq!(tree.parent(Ref::Node(8, ROOT)), at(2));
    assert_eq!(tree.focus(), Some((8, ROOT)));
    assert_eq!(tree.rect(Ref::Node(8, 2)), Rect::new(2., 353., 200., 20.));
    assert_eq!(tree.at_point(10., 360.), Some(Ref::Node(8, 2)));
    assert!(!told(&tree.forget(8)).is_empty());
    assert_eq!(tree.focus(), Some((PAGE, 2)));
    // A page process that says its frame shows the page it is in.
    let ring = Node { frame: Some(Frame { page: PAGE, ..Default::default() }), no_text: true, ..node(2, Role::InternalFrame, &[]) };
    tree.take(PAGE, Update { focus: 2, ..whole(vec![item(node(ROOT, Role::DocumentWeb, &[2])), item(ring)]) });
    assert_eq!(tree.children(at(2)), []);
    assert_eq!(tree.focus(), Some((PAGE, 2)));
    assert_eq!(tree.parent(at(ROOT)), Ref::View);
}

/// Elements that are each other's parents: from a page process that is not to be trusted.
#[test]
fn a_ring_of_elements() {
    let mut tree = loaded();
    tree.take(PAGE, whole(vec![item(node(ROOT, Role::DocumentWeb, &[2])), item(node(2, Role::Section, &[3])), item(node(3, Role::Section, &[2]))]));
    assert!(tree.top().is_none());
    tree.take(PAGE, page());
    assert!(tree.top().is_some());
}

#[test]
fn relations_both_ways() {
    let mut tree = Tree::default();
    let field = Node { relations: vec![(Relation::LabelledBy, vec![3, 77])], ..node(2, Role::Entry, &[]) };
    tree.take(PAGE, whole(vec![item(node(ROOT, Role::DocumentWeb, &[2, 3])), item(field), item(node(3, Role::Label, &[]))]));
    assert_eq!(one(&tree, 2, "Accessible", "GetRelationSet", &[]), Val::Relations(vec![(2, vec![at(3)])]));
    assert_eq!(one(&tree, 3, "Accessible", "GetRelationSet", &[]), Val::Relations(vec![(1, vec![at(2)])]));
}
