//! What kweb's pages say to assistive technology, a screen reader before all.
//!
//! - [`page`]: what a page's script thread sends of its document: elements with their role,
//!   name and states, the texts, and where all of it is. First all, then what changed.
//! - [`tree`]: the same put together again in Kite's process for a whole view, with the
//!   frames in their places, and what happened when something changed, as events.
//! - [`text`]: the text of an element as AT-SPI has it, with a character that stands for each
//!   element in it; its characters, words and lines.
//! - [`table`]: which cell of a table is where.
//! - [`answer`]: the calls of AT-SPI's interfaces, answered from the tree.
//!
//! Nothing in here knows of Servo, Qt or D-Bus.

pub mod answer;
pub mod page;
pub mod table;
pub mod text;
pub mod tree;

pub use page::{Id, Item, Node, Rect, Relation, Role, State, Text, Update};
pub use tree::{Event, Ref, Tree, Val};
