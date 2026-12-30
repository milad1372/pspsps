//! Tells screen readers what is in the window. The app draws its window itself, so nothing else would.
use crate::page::{Spoken, SpokenKind};
use accesskit::{Action, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};

const WINDOW: NodeId = NodeId(u64::MAX - 1);

pub fn tree(title: &str, parts: Vec<Spoken>, focus: Option<u64>, scale: f64) -> TreeUpdate {
    let mut window = Node::new(Role::Window);
    window.set_label(title);
    window.set_children(parts.iter().map(|p| NodeId(p.id)).collect::<Vec<_>>());
    let focus = focus.filter(|f| parts.iter().any(|p| p.id == *f)).map_or(WINDOW, NodeId);
    let mut nodes = vec![(WINDOW, window)];
    nodes.extend(parts.into_iter().map(|p| (NodeId(p.id), node(p, scale))));
    TreeUpdate { nodes, tree: Some(TreeInfo::new(WINDOW)), tree_id: TreeId::ROOT, focus }
}

fn node(part: Spoken, scale: f64) -> Node {
    let mut node = Node::new(match part.kind {
        SpokenKind::Text => Role::Label,
        SpokenKind::Button => Role::Button,
        SpokenKind::Switch(_) => Role::Switch,
        SpokenKind::Choice(_) => Role::ComboBox,
        SpokenKind::Option(_) => Role::RadioButton,
        SpokenKind::Field(_) => Role::TextInput,
    });
    let at = |v: f32| f64::from(v) * scale;
    node.set_bounds(Rect::new(at(part.place.left()), at(part.place.top()), at(part.place.right()), at(part.place.bottom())));
    match part.kind {
        SpokenKind::Text => {
            // The words of a label are its value.
            node.set_value(part.label);
            return node;
        }
        SpokenKind::Switch(on) | SpokenKind::Option(on) => node.set_toggled(if on { Toggled::True } else { Toggled::False }),
        SpokenKind::Choice(text) => node.set_value(text),
        SpokenKind::Field(text) => {
            node.set_value(text);
            node.add_action(Action::SetValue);
        }
        SpokenKind::Button => {}
    }
    node.set_label(part.label);
    node.add_action(Action::Click);
    node.add_action(Action::Focus);
    node
}
