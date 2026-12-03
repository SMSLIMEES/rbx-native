//! Changing a document's instances: properties, names, attributes, tags,
//! inserting, deleting, duplicating, copy and paste. Every change is one
//! step of the document's undo history.
//!
//! A deleted subtree is not dropped: it moves, with its referents, into
//! the document's `trash` DOM, so undoing the delete moves the very same
//! instances back (and `Ref` properties pointing at them work again).

use rbx_dom::{attributes, Content, Ref, Variant, WeakDom};
use rbx_reflection::ReflectionDatabase;

use crate::document::{is_script_class, Document, Kind};

/// One undoable change.
#[derive(Clone, Debug)]
pub enum Op {
    /// A stored property changed (`None`: not stored, i.e. the default).
    Property {
        referent: Ref,
        key: String,
        old: Option<Variant>,
        new: Option<Variant>,
    },
    Name {
        referent: Ref,
        old: String,
        new: String,
    },
    /// A subtree was added (insert, paste, duplicate). While undone it
    /// waits in the trash.
    Added {
        root: Ref,
        parent: Option<Ref>,
        index: usize,
    },
    /// A subtree was deleted; it waits in the trash until undone.
    Removed {
        root: Ref,
        parent: Option<Ref>,
        index: usize,
    },
    /// A subtree moved to another parent (or another place among its
    /// siblings).
    Moved {
        root: Ref,
        from: (Option<Ref>, usize),
        to: (Option<Ref>, usize),
    },
    /// Several changes that undo as one (a paste of many objects).
    Batch(Vec<Op>),
}

impl Op {
    /// Whether the step adds or removes instances.
    pub fn is_structural(&self) -> bool {
        match self {
            Op::Added { .. } | Op::Removed { .. } | Op::Moved { .. } => true,
            Op::Batch(ops) => ops.iter().any(Op::is_structural),
            _ => false,
        }
    }
}

/// How many steps back undo reaches.
const UNDO_LIMIT: usize = 400;

/// What Studio writes into a new script.
const NEW_SCRIPT_SOURCE: &str = "print(\"Hello world!\")\n";

impl Document {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Whether instances changed since the file was opened or saved
    /// (scripts' text is tracked apart, see [`Document::is_edited`]).
    pub fn structure_dirty(&self) -> bool {
        self.saved_at != Some(self.undo.len())
    }

    /// How many changes to instances are unsaved, for "save changes?".
    pub fn change_count(&self) -> usize {
        match self.saved_at {
            Some(at) => self
                .undo
                .len()
                .abs_diff(at)
                .max(usize::from(self.structure_dirty())),
            None => self.undo.len().max(1),
        }
    }

    fn push(&mut self, op: Op) {
        for dropped in std::mem::take(&mut self.redo) {
            self.forget(&dropped, true);
        }
        if self.saved_at.is_some_and(|at| at > self.undo.len()) {
            // The saved state was in the redo history just dropped.
            self.saved_at = None;
        }
        let structural = op.is_structural();
        self.revision += 1;
        self.undo.push(op);
        if structural {
            self.recount();
        }
        if self.undo.len() > UNDO_LIMIT {
            let oldest = self.undo.remove(0);
            self.forget(&oldest, false);
            self.saved_at = match self.saved_at {
                Some(0) | None => None,
                Some(at) => Some(at - 1),
            };
        }
        self.dom.take_changes();
    }

    /// Drops what the trash holds for a step that can no longer be reached:
    /// an undone add (`undone`) or a delete that fell off the history.
    fn forget(&mut self, op: &Op, undone: bool) {
        match op {
            Op::Added { root, .. } if undone => {
                self.trash.remove(*root);
            }
            Op::Removed { root, .. } if !undone => {
                self.trash.remove(*root);
            }
            Op::Batch(ops) => {
                for op in ops {
                    self.forget(op, undone);
                }
            }
            _ => {}
        }
    }

    /// Steps back; returns the instance the step was about, to show it.
    pub fn undo(&mut self) -> Option<Option<Ref>> {
        let op = self.undo.pop()?;
        self.revision += 1;
        let focus = self.apply(&op, false);
        if op.is_structural() {
            self.recount();
        }
        self.redo.push(op);
        self.dom.take_changes();
        Some(focus)
    }

    pub fn redo(&mut self) -> Option<Option<Ref>> {
        let op = self.redo.pop()?;
        self.revision += 1;
        let focus = self.apply(&op, true);
        if op.is_structural() {
            self.recount();
        }
        self.undo.push(op);
        self.dom.take_changes();
        Some(focus)
    }

    fn apply(&mut self, op: &Op, forward: bool) -> Option<Ref> {
        match op {
            Op::Property {
                referent,
                key,
                old,
                new,
            } => {
                let value = if forward { new } else { old };
                match value {
                    Some(value) => {
                        let _ = self.dom.set_property(*referent, key, value.clone());
                    }
                    None => {
                        let _ = self.dom.remove_property(*referent, key);
                    }
                }
                Some(*referent)
            }
            Op::Name { referent, old, new } => {
                let _ = self
                    .dom
                    .set_name(*referent, if forward { new } else { old });
                Some(*referent)
            }
            Op::Added {
                root,
                parent,
                index,
            } => {
                if forward {
                    self.restore(*root, *parent, *index);
                    Some(*root)
                } else {
                    self.discard(*root);
                    *parent
                }
            }
            Op::Removed {
                root,
                parent,
                index,
            } => {
                if forward {
                    self.discard(*root);
                    *parent
                } else {
                    self.restore(*root, *parent, *index);
                    Some(*root)
                }
            }
            Op::Moved { root, from, to } => {
                let (parent, index) = if forward { to } else { from };
                self.dom.set_parent(*root, *parent);
                self.dom.move_to_index(*root, *index);
                Some(*root)
            }
            Op::Batch(ops) => {
                let mut focus = None;
                if forward {
                    for op in ops {
                        focus = self.apply(op, true).or(focus);
                    }
                } else {
                    for op in ops.iter().rev() {
                        focus = self.apply(op, false).or(focus);
                    }
                }
                focus
            }
        }
    }

    fn discard(&mut self, root: Ref) {
        self.dom.move_subtrees(&[root], &mut self.trash);
    }

    fn restore(&mut self, root: Ref, parent: Option<Ref>, index: usize) {
        self.trash.move_subtrees(&[root], &mut self.dom);
        self.dom.set_parent(root, parent);
        self.dom.move_to_index(root, index);
    }

    // ---- properties ------------------------------------------------------

    /// Sets property `name` (any spelling) to `value`, converted to the
    /// type the instance holds it as. Returns whether anything changed.
    pub fn set_property(
        &mut self,
        referent: Ref,
        name: &str,
        value: Variant,
    ) -> Result<bool, String> {
        if name == "Name" {
            return match value {
                Variant::String(text) => self.rename(referent, &text),
                _ => Err(tr!("имя — это текст", "a name is text").into()),
            };
        }
        let database = ReflectionDatabase::shared();
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        if matches!(name, "ClassName" | "Source" | "Parent") {
            return Err(trf!(
                "{name} здесь не меняется",
                "{name} can't be changed here"
            ));
        }
        let (key, value) = match database.stored_or_default(instance, name) {
            Some((key, like)) => (key.to_string(), coerce(value, like)),
            None => (name.to_string(), value),
        };
        let old = instance.properties().get(&key).cloned();
        if old.as_ref() == Some(&value) {
            return Ok(false);
        }
        self.set_raw(referent, key, old, Some(value));
        Ok(true)
    }

    /// Clears a stored property, so the class default applies.
    pub fn reset_property(&mut self, referent: Ref, name: &str) -> Result<bool, String> {
        let database = ReflectionDatabase::shared();
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        let class = instance.class().to_string();
        let keys: Vec<String> = database
            .stored_names(&class, name)
            .into_iter()
            .map(str::to_string)
            .chain(std::iter::once(name.to_string()))
            .collect();
        let mut ops = Vec::new();
        for key in keys {
            if let Some(old) = self
                .dom
                .get(referent)
                .and_then(|instance| instance.properties().get(&key).cloned())
            {
                let _ = self.dom.remove_property(referent, &key);
                ops.push(Op::Property {
                    referent,
                    key,
                    old: Some(old),
                    new: None,
                });
            }
        }
        if ops.is_empty() {
            return Ok(false);
        }
        self.push(if ops.len() == 1 {
            ops.remove(0)
        } else {
            Op::Batch(ops)
        });
        Ok(true)
    }

    fn set_raw(&mut self, referent: Ref, key: String, old: Option<Variant>, new: Option<Variant>) {
        match &new {
            Some(value) => {
                let _ = self.dom.set_property(referent, &key, value.clone());
            }
            None => {
                let _ = self.dom.remove_property(referent, &key);
            }
        }
        self.push(Op::Property {
            referent,
            key,
            old,
            new,
        });
    }

    pub fn rename(&mut self, referent: Ref, name: &str) -> Result<bool, String> {
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        if name.chars().count() > 100 {
            return Err(tr!(
                "имя длиннее 100 символов",
                "the name is longer than 100 characters"
            )
            .into());
        }
        let old = instance.name().to_string();
        if old == name {
            return Ok(false);
        }
        let _ = self.dom.set_name(referent, name);
        self.push(Op::Name {
            referent,
            old,
            new: name.to_string(),
        });
        Ok(true)
    }

    // ---- attributes and tags ---------------------------------------------

    /// Sets attribute `name` (`None` removes it).
    pub fn set_attribute(
        &mut self,
        referent: Ref,
        name: &str,
        value: Option<Variant>,
    ) -> Result<bool, String> {
        valid_attribute_name(name)?;
        self.rewrite_attributes(referent, |blob| {
            attributes::set_attribute(blob, name, value.as_ref(), None)
        })
    }

    /// Renames attribute `old` to `new`, keeping its value.
    pub fn rename_attribute(
        &mut self,
        referent: Ref,
        old: &str,
        new: &str,
    ) -> Result<bool, String> {
        if old == new {
            return Ok(false);
        }
        valid_attribute_name(new)?;
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        let current = instance.attributes();
        let value = current
            .get(old)
            .cloned()
            .ok_or(tr!("такого атрибута нет", "no such attribute"))?;
        if current.contains_key(new) {
            return Err(trf!(
                "атрибут «{new}» уже есть",
                "attribute “{new}” already exists"
            ));
        }
        let enum_type = attributes::enum_types(instance.properties().get("AttributesSerialize"))
            .get(old)
            .cloned();
        self.rewrite_attributes(referent, |blob| {
            let removed = attributes::set_attribute(blob, old, None, None)?;
            attributes::set_attribute(Some(&removed), new, Some(&value), enum_type.as_deref())
        })
    }

    fn rewrite_attributes(
        &mut self,
        referent: Ref,
        change: impl FnOnce(Option<&Variant>) -> Option<Variant>,
    ) -> Result<bool, String> {
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        let old = instance.properties().get("AttributesSerialize").cloned();
        let new = change(old.as_ref()).ok_or(tr!(
            "атрибуты этого объекта не читаются",
            "this object's attributes can't be read"
        ))?;
        let new = match &new {
            Variant::String(text) if text.is_empty() => None,
            _ => Some(new),
        };
        if new == old {
            return Ok(false);
        }
        self.set_raw(referent, "AttributesSerialize".into(), old, new);
        Ok(true)
    }

    /// Replaces the instance's `CollectionService` tags.
    pub fn set_tags(&mut self, referent: Ref, tags: &[String]) -> Result<bool, String> {
        for tag in tags {
            valid_tag(tag)?;
        }
        let instance = self
            .dom
            .get(referent)
            .ok_or(tr!("объекта больше нет", "the object is gone"))?;
        let current: Vec<String> = instance.tags().iter().map(|tag| tag.to_string()).collect();
        if current == tags {
            return Ok(false);
        }
        let old = instance.properties().get("Tags").cloned();
        let new = if tags.is_empty() {
            None
        } else {
            let refs: Vec<&str> = tags.iter().map(String::as_str).collect();
            Some(Variant::String(attributes::encode_tags(&refs)))
        };
        self.set_raw(referent, "Tags".into(), old, new);
        Ok(true)
    }

    // ---- the tree ----------------------------------------------------------

    /// Where an insert or paste with no target goes: the Workspace of a
    /// place, the root of a model.
    pub fn default_parent(&self) -> Option<Ref> {
        if self.kind != Kind::Place {
            return None;
        }
        self.dom.root_refs().iter().copied().find(|root| {
            self.dom
                .get(*root)
                .is_some_and(|i| i.class() == "Workspace")
        })
    }

    /// Adds a new `class` under `parent`, named after its class.
    pub fn insert(&mut self, class: &str, parent: Option<Ref>) -> Result<Ref, String> {
        let database = ReflectionDatabase::shared();
        if database.class(class).is_none() {
            return Err(trf!("класса {class} нет", "there is no class {class}"));
        }
        if !database.is_creatable(class) || database.is_service(class) {
            return Err(trf!("{class} нельзя создать", "{class} can't be created"));
        }
        let parent = parent.or_else(|| self.default_parent());
        if let Some(parent) = parent {
            if self.dom.get(parent).is_none() {
                return Err(tr!("объекта больше нет", "the object is gone").into());
            }
        }
        let referent = self.dom.new_instance(class, class, parent);
        if is_script_class(class) {
            if let Some(instance) = self.dom.get_mut(referent) {
                instance
                    .properties_mut()
                    .insert("Source".into(), Variant::String(NEW_SCRIPT_SOURCE.into()));
            }
        }
        let index = self.dom.index_in_parent(referent).unwrap_or(0);
        self.push(Op::Added {
            root: referent,
            parent,
            index,
        });
        Ok(referent)
    }

    /// Whether `referent` may be deleted (or cut): not a service.
    pub fn can_delete(&self, referent: Ref) -> bool {
        self.dom.get(referent).is_some_and(|instance| {
            !ReflectionDatabase::shared().is_service(instance.class())
                && !(self.kind == Kind::Place && self.dom.parent(referent).is_none())
        })
    }

    pub fn delete(&mut self, referent: Ref) -> Result<(), String> {
        if !self.can_delete(referent) {
            return Err(tr!("службу удалить нельзя", "a service can't be deleted").into());
        }
        let parent = self.dom.parent(referent);
        let index = self.dom.index_in_parent(referent).unwrap_or(0);
        self.discard(referent);
        self.push(Op::Removed {
            root: referent,
            parent,
            index,
        });
        Ok(())
    }

    /// Whether `referent` may go under `parent` (`None`: the root of a
    /// model): not into itself or its own subtree, not a service, and only
    /// a model has room at the root.
    pub fn can_move_to(&self, referent: Ref, parent: Option<Ref>) -> Result<(), String> {
        if !self.can_delete(referent) {
            return Err(tr!("службу переместить нельзя", "a service can't be moved").into());
        }
        match parent {
            None if self.kind == Kind::Place => Err(tr!(
                "в корень плейса можно класть только службы",
                "only services go at the root of a place"
            )
            .into()),
            None => Ok(()),
            Some(parent) => {
                if self.dom.get(parent).is_none() {
                    return Err(tr!("объекта больше нет", "the object is gone").into());
                }
                let mut at = Some(parent);
                while let Some(ancestor) = at {
                    if ancestor == referent {
                        return Err(tr!(
                            "нельзя переместить объект внутрь него самого",
                            "an object can't be moved into itself"
                        )
                        .into());
                    }
                    at = self.dom.parent(ancestor);
                }
                Ok(())
            }
        }
    }

    /// Moves `referent` (with everything under it) to the end of
    /// `parent`'s children. Returns whether anything changed.
    pub fn move_to(&mut self, referent: Ref, parent: Option<Ref>) -> Result<bool, String> {
        self.can_move_to(referent, parent)?;
        let from = (
            self.dom.parent(referent),
            self.dom.index_in_parent(referent).unwrap_or(0),
        );
        if from.0 == parent {
            return Ok(false);
        }
        self.dom.set_parent(referent, parent);
        let to = (parent, self.dom.index_in_parent(referent).unwrap_or(0));
        self.push(Op::Moved {
            root: referent,
            from,
            to,
        });
        Ok(true)
    }

    /// Every instance `referent` may move under, in tree order with its
    /// depth: the candidates for "move to…". `None` is a model's root.
    pub fn move_targets(&self, referent: Ref) -> Vec<(Option<Ref>, usize)> {
        let mut out = Vec::new();
        if self.kind != Kind::Place {
            out.push((None, 0));
        }
        let base = usize::from(self.kind != Kind::Place);
        let mut stack: Vec<(Ref, usize)> = self
            .dom
            .root_refs()
            .iter()
            .rev()
            .map(|&root| (root, base))
            .collect();
        while let Some((at, depth)) = stack.pop() {
            if at == referent {
                continue;
            }
            out.push((Some(at), depth));
            if let Some(instance) = self.dom.get(at) {
                for &child in instance.children().iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
        }
        out
    }

    /// A copy of `referent` next to it.
    pub fn duplicate(&mut self, referent: Ref) -> Result<Ref, String> {
        if !self.can_delete(referent) {
            return Err(tr!("службу копировать нельзя", "a service can't be copied").into());
        }
        let parent = self.dom.parent(referent);
        let index = self.dom.index_in_parent(referent).unwrap_or(0) + 1;
        let copy = copy_within(&mut self.dom, referent, parent);
        self.dom.move_to_index(copy, index);
        self.push(Op::Added {
            root: copy,
            parent,
            index,
        });
        Ok(copy)
    }

    /// Puts copies of the clipboard's objects under `parent`.
    pub fn paste(
        &mut self,
        clipboard: &Clipboard,
        parent: Option<Ref>,
    ) -> Result<Vec<Ref>, String> {
        if clipboard.roots.is_empty() {
            return Err(tr!("буфер пуст", "the clipboard is empty").into());
        }
        let parent = parent.or_else(|| self.default_parent());
        if let Some(parent) = parent {
            if self.dom.get(parent).is_none() {
                return Err(tr!("объекта больше нет", "the object is gone").into());
            }
        }
        let copies = copy_subtrees(&clipboard.dom, &clipboard.roots, &mut self.dom, parent);
        let mut ops: Vec<Op> = copies
            .iter()
            .map(|&root| Op::Added {
                root,
                parent,
                index: self.dom.index_in_parent(root).unwrap_or(0),
            })
            .collect();
        self.push(if ops.len() == 1 {
            ops.remove(0)
        } else {
            Op::Batch(ops)
        });
        Ok(copies)
    }
}

/// Objects copied or cut, kept apart from any document (so they paste
/// into another file too).
#[derive(Clone, Debug, Default)]
pub struct Clipboard {
    dom: WeakDom,
    roots: Vec<Ref>,
}

impl Clipboard {
    pub fn copy(dom: &WeakDom, referents: &[Ref]) -> Clipboard {
        let mut clipboard = Clipboard::default();
        clipboard.roots = copy_subtrees(dom, referents, &mut clipboard.dom, None);
        clipboard
    }

    pub fn is_empty(&self) -> bool {
        self.roots.is_empty()
    }

    /// "Part" or "3 объекта", for the menu.
    pub fn label(&self) -> String {
        match self.roots.as_slice() {
            [] => String::new(),
            [one] => self
                .dom
                .get(*one)
                .map(|instance| instance.name().to_string())
                .unwrap_or_default(),
            many => crate::props::plural(many.len(), "объект", "объекта", "объектов"),
        }
    }
}

/// Copies `root`'s subtree under `parent` in the same DOM.
fn copy_within(dom: &mut WeakDom, root: Ref, parent: Option<Ref>) -> Ref {
    let mut scratch = WeakDom::new();
    let roots = copy_subtrees(dom, &[root], &mut scratch, None);
    copy_subtrees(&scratch, &roots, dom, parent)[0]
}

/// Copies each subtree of `roots` in `source` under `parent` in `target`,
/// as new instances. `Ref` properties (and `Instance` attributes) that
/// point inside the copied subtrees follow the copies; ones pointing
/// elsewhere stay as they were. Identities a copy must not share (the
/// `UniqueId`, a script's GUID) are left for Roblox to make anew.
pub fn copy_subtrees(
    source: &WeakDom,
    roots: &[Ref],
    target: &mut WeakDom,
    parent: Option<Ref>,
) -> Vec<Ref> {
    let mut map = std::collections::HashMap::new();
    let mut order = Vec::new();
    let mut copies = Vec::new();
    for &root in roots {
        if source.get(root).is_none() {
            continue;
        }
        let mut stack = vec![(root, parent)];
        while let Some((from, into)) = stack.pop() {
            let Some(instance) = source.get(from) else {
                continue;
            };
            let to = target.new_instance(instance.class(), instance.name(), into);
            map.insert(from, to);
            order.push((from, to));
            if from == root {
                copies.push(to);
            }
            for &child in instance.children().iter().rev() {
                stack.push((child, Some(to)));
            }
        }
    }
    // Children were pushed reversed and popped in order; `new_instance`
    // appends, so siblings keep their order.
    for (from, to) in order {
        let Some(instance) = source.get(from) else {
            continue;
        };
        let properties: Vec<(String, Variant)> = instance
            .properties()
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "UniqueId" | "ScriptGuid" | "HistoryId"))
            .map(|(key, value)| {
                let value = match value {
                    Variant::Ref(referent) => {
                        Variant::Ref(map.get(referent).copied().unwrap_or(*referent))
                    }
                    Variant::Content(Content::Object(referent)) => Variant::Content(
                        Content::Object(map.get(referent).copied().unwrap_or(*referent)),
                    ),
                    _ if key == "AttributesSerialize" => attributes::remap_refs(value, |old| {
                        Some(map.get(&old).copied().unwrap_or(old))
                    })
                    .unwrap_or_else(|| value.clone()),
                    _ => value.clone(),
                };
                (key.clone(), value)
            })
            .collect();
        if let Some(copy) = target.get_mut(to) {
            copy.properties_mut().extend(properties);
        }
    }
    target.take_changes();
    copies
}

/// Converts `value` to the variant type `like` is, where the two are
/// spellings of one thing (a part's colour is saved as `Color3uint8`; a
/// number typed in is `Float64` but the property may be `Float32`).
/// What the insert picker offers first, in this order.
pub const COMMON_CLASSES: &[&str] = &[
    "Part",
    "Model",
    "Folder",
    "Script",
    "LocalScript",
    "ModuleScript",
    "MeshPart",
    "WedgePart",
    "SpawnLocation",
    "Attachment",
    "Weld",
    "WeldConstraint",
    "RemoteEvent",
    "RemoteFunction",
    "BindableEvent",
    "StringValue",
    "IntValue",
    "NumberValue",
    "BoolValue",
    "ObjectValue",
    "ScreenGui",
    "Frame",
    "TextLabel",
    "TextButton",
    "TextBox",
    "ImageLabel",
    "ImageButton",
    "UICorner",
    "UIListLayout",
    "SurfaceGui",
    "BillboardGui",
    "ProximityPrompt",
    "ClickDetector",
    "Sound",
    "PointLight",
    "SpotLight",
    "ParticleEmitter",
    "Decal",
    "Texture",
    "Tool",
    "Humanoid",
    "Animation",
    "Highlight",
];

/// Every class an insert can make: creatable, not a service, not
/// deprecated or hidden; the common ones first, then by name.
pub fn insertable_classes() -> &'static [String] {
    static LIST: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LIST.get_or_init(|| {
        let database = ReflectionDatabase::shared();
        let ok = |class: &str| {
            database.class(class).is_some()
                && database.is_creatable(class)
                && !database.is_service(class)
                && database.is_browsable(class)
                && !database
                    .class_tags(class)
                    .iter()
                    .any(|tag| tag == "Deprecated" || tag == "NotBrowsable")
        };
        let mut out: Vec<String> = COMMON_CLASSES
            .iter()
            .filter(|class| ok(class))
            .map(|class| (*class).to_string())
            .collect();
        let mut rest: Vec<String> = database
            .class_names()
            .filter(|class| ok(class) && !COMMON_CLASSES.contains(class))
            .map(str::to_string)
            .collect();
        rest.sort();
        out.extend(rest);
        out
    })
}

pub fn coerce(value: Variant, like: &Variant) -> Variant {
    match (value, like) {
        (Variant::Color3(color), Variant::Color3uint8 { .. }) => {
            let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
            Variant::Color3uint8 {
                r: byte(color.r),
                g: byte(color.g),
                b: byte(color.b),
            }
        }
        (Variant::Color3uint8 { r, g, b }, Variant::Color3(_)) => {
            Variant::Color3(rbx_dom::Color3Data {
                r: f32::from(r) / 255.0,
                g: f32::from(g) / 255.0,
                b: f32::from(b) / 255.0,
            })
        }
        (Variant::Float64(n), Variant::Float32(_)) => Variant::Float32(n as f32),
        (Variant::Float32(n), Variant::Float64(_)) => Variant::Float64(f64::from(n)),
        (Variant::Float64(n), Variant::Int32(_)) => Variant::Int32(n.round() as i32),
        (Variant::Float64(n), Variant::Int64(_)) => Variant::Int64(n.round() as i64),
        (Variant::Int32(n), Variant::Int64(_)) => Variant::Int64(i64::from(n)),
        (Variant::Int64(n), Variant::Int32(_)) => Variant::Int32(n as i32),
        (Variant::Int32(n), Variant::Float32(_)) => Variant::Float32(n as f32),
        (Variant::Int32(n), Variant::Float64(_)) => Variant::Float64(f64::from(n)),
        (Variant::String(text), Variant::Content(_)) => Variant::Content(if text.is_empty() {
            Content::None
        } else {
            Content::Uri(text)
        }),
        (Variant::Vector3(v), Variant::Vector3int16 { .. }) => Variant::Vector3int16 {
            x: v.x.round() as i16,
            y: v.y.round() as i16,
            z: v.z.round() as i16,
        },
        (value, _) => value,
    }
}

/// Roblox's rules for attribute names.
pub fn valid_attribute_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(tr!("у атрибута должно быть имя", "an attribute needs a name").into());
    }
    if name.len() > 100 {
        return Err(tr!(
            "имя атрибута длиннее 100 символов",
            "the attribute name is longer than 100 characters"
        )
        .into());
    }
    if name.starts_with("RBX") {
        return Err(tr!(
            "имена на RBX зарезервированы Roblox",
            "names starting with RBX are reserved by Roblox"
        )
        .into());
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(tr!(
            "в имени атрибута только латиница, цифры и _",
            "attribute names allow only Latin letters, digits and _"
        )
        .into());
    }
    Ok(())
}

pub fn valid_tag(tag: &str) -> Result<(), String> {
    if tag.is_empty() {
        return Err(tr!("пустой тег", "empty tag").into());
    }
    if tag.contains('\0') {
        return Err(tr!(
            "в теге недопустимый символ",
            "the tag has an invalid character"
        )
        .into());
    }
    if tag.chars().count() > 100 {
        return Err(tr!(
            "тег длиннее 100 символов",
            "the tag is longer than 100 characters"
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Format;
    use rbx_dom::Vector3Data;

    fn place() -> Document {
        let mut dom = WeakDom::new();
        let workspace = dom.new_instance("Workspace", "Workspace", None);
        let model = dom.new_instance("Model", "Car", Some(workspace));
        let body = dom.new_instance("Part", "Body", Some(model));
        let weld = dom.new_instance("WeldConstraint", "Weld", Some(model));
        dom.set_property(weld, "Part0", Variant::Ref(body)).unwrap();
        dom.new_instance("Part", "Wheel", Some(model));
        dom.new_instance("ReplicatedStorage", "ReplicatedStorage", None);
        Document::open("p.rbxl", &rbx_binary::serialize(&dom).unwrap()).unwrap()
    }

    fn find(doc: &Document, name: &str) -> Ref {
        let dom = doc.dom();
        let mut stack = dom.root_refs().to_vec();
        while let Some(r) = stack.pop() {
            let instance = dom.get(r).unwrap();
            if instance.name() == name {
                return r;
            }
            stack.extend_from_slice(instance.children());
        }
        panic!("no {name}");
    }

    fn names(doc: &Document, parent: Ref) -> Vec<String> {
        doc.dom()
            .get(parent)
            .unwrap()
            .children()
            .iter()
            .map(|c| doc.dom().get(*c).unwrap().name().to_string())
            .collect()
    }

    #[test]
    fn properties_coerce_undo_and_dirty() {
        let mut doc = place();
        let body = find(&doc, "Body");
        assert!(!doc.is_dirty());
        // Color typed as Color3 lands as the Color3uint8 parts save.
        let red = Variant::Color3(rbx_dom::Color3Data {
            r: 1.0,
            g: 0.0,
            b: 0.0,
        });
        assert!(doc.set_property(body, "Color", red).unwrap());
        assert!(doc.is_dirty());
        let stored = doc
            .dom()
            .get(body)
            .unwrap()
            .properties()
            .get("Color3uint8")
            .cloned();
        assert_eq!(stored, Some(Variant::Color3uint8 { r: 255, g: 0, b: 0 }));
        // A number typed as Float64 becomes the Float32 Transparency is.
        doc.set_property(body, "Transparency", Variant::Float64(0.5))
            .unwrap();
        assert_eq!(
            doc.dom()
                .get(body)
                .unwrap()
                .properties()
                .get("Transparency"),
            Some(&Variant::Float32(0.5))
        );
        doc.rename(body, "Chassis").unwrap();
        assert_eq!(doc.dom().get(body).unwrap().name(), "Chassis");
        doc.undo();
        doc.undo();
        doc.undo();
        assert_eq!(doc.dom().get(body).unwrap().name(), "Body");
        assert!(
            doc.dom()
                .get(body)
                .unwrap()
                .properties()
                .get("Color3uint8")
                .is_none()
                || !doc.is_dirty()
        );
        assert!(!doc.is_dirty(), "back to what was opened");
        doc.redo();
        assert!(doc.is_dirty());
    }

    #[test]
    fn delete_and_undo_restores_the_same_instances_in_place() {
        let mut doc = place();
        let model = find(&doc, "Car");
        let body = find(&doc, "Body");
        let weld = find(&doc, "Weld");
        doc.delete(body).unwrap();
        assert!(doc.dom().get(body).is_none());
        assert_eq!(names(&doc, model), ["Weld", "Wheel"]);
        doc.undo();
        assert_eq!(names(&doc, model), ["Body", "Weld", "Wheel"]);
        // The weld's reference works again: same referent.
        assert_eq!(
            doc.dom().get(weld).unwrap().properties().get("Part0"),
            Some(&Variant::Ref(body))
        );
        // Services stay.
        let storage = find(&doc, "ReplicatedStorage");
        assert!(doc.delete(storage).is_err());
    }

    #[test]
    fn move_to_another_parent_and_back() {
        let mut doc = place();
        let model = find(&doc, "Car");
        let body = find(&doc, "Body");
        let weld = find(&doc, "Weld");
        let storage = find(&doc, "ReplicatedStorage");
        assert!(doc.move_to(body, Some(storage)).unwrap());
        assert_eq!(names(&doc, model), ["Weld", "Wheel"]);
        assert_eq!(names(&doc, storage), ["Body"]);
        // Same instance: the weld still points at it.
        assert_eq!(
            doc.dom().get(weld).unwrap().properties().get("Part0"),
            Some(&Variant::Ref(body))
        );
        assert!(doc.is_dirty());
        doc.undo();
        assert_eq!(names(&doc, model), ["Body", "Weld", "Wheel"]);
        assert!(!doc.is_dirty());
        doc.redo();
        assert_eq!(names(&doc, storage), ["Body"]);
        // Not into itself, not a service, not to a place's root.
        assert!(doc.move_to(model, Some(model)).is_err());
        let wheel = find(&doc, "Wheel");
        assert!(doc.move_to(model, Some(wheel)).is_err());
        assert!(doc.move_to(storage, Some(model)).is_err());
        assert!(doc.move_to(model, None).is_err());
        // Already there: nothing to undo.
        let steps = doc.change_count();
        assert!(!doc.move_to(wheel, Some(model)).unwrap());
        assert_eq!(doc.change_count(), steps);
        // The candidates leave out the object's own subtree.
        let targets = doc.move_targets(model);
        assert!(targets
            .iter()
            .all(|(r, _)| *r != Some(model) && *r != Some(wheel)));
        assert!(targets.contains(&(Some(storage), 0)));
    }

    #[test]
    fn insert_duplicate_paste() {
        let mut doc = place();
        let model = find(&doc, "Car");
        let original_body = find(&doc, "Body");
        let script = doc.insert("Script", Some(model)).unwrap();
        assert_eq!(doc.source(script).as_deref(), Some(NEW_SCRIPT_SOURCE));
        assert!(doc.insert("Workspace", None).is_err());
        assert!(doc.insert("NoSuchClass", None).is_err());
        // No parent in a place: the Workspace.
        let part = doc.insert("Part", None).unwrap();
        assert_eq!(
            doc.dom()
                .get(doc.dom().parent(part).unwrap())
                .unwrap()
                .class(),
            "Workspace"
        );

        // A duplicate sits right after the original; refs inside follow.
        let copy = doc.duplicate(model).unwrap();
        let workspace = doc.default_parent().unwrap();
        assert_eq!(names(&doc, workspace), ["Car", "Car", "Part"]);
        let copied = doc.dom().get(copy).unwrap();
        let body = copied.children()[0];
        let weld = copied.children()[1];
        assert_eq!(
            doc.dom().get(weld).unwrap().properties().get("Part0"),
            Some(&Variant::Ref(body))
        );
        assert_ne!(body, original_body);

        // Copy into the clipboard, paste twice (into another document too).
        let clipboard = Clipboard::copy(doc.dom(), &[model]);
        assert_eq!(clipboard.label(), "Car");
        let pasted = doc.paste(&clipboard, Some(part)).unwrap();
        assert_eq!(names(&doc, part), ["Car"]);
        doc.undo();
        assert!(doc.dom().get(pasted[0]).is_none());
        let mut other = place();
        other.paste(&clipboard, None).unwrap();
        assert_eq!(
            names(&other, other.default_parent().unwrap()),
            ["Car", "Car"]
        );

        // Everything saved survives a round trip.
        let bytes = doc.encode(Format::Binary).unwrap();
        let reopened = Document::open("p.rbxl", &bytes).unwrap();
        assert_eq!(reopened.instance_count(), doc.instance_count_now());
    }

    #[test]
    fn attributes_and_tags_round_trip() {
        let mut doc = place();
        let body = find(&doc, "Body");
        doc.set_attribute(body, "Speed", Some(Variant::Float64(16.0)))
            .unwrap();
        doc.set_attribute(body, "Team", Some(Variant::String("Red".into())))
            .unwrap();
        doc.set_attribute(
            body,
            "Offset",
            Some(Variant::Vector3(Vector3Data {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            })),
        )
        .unwrap();
        assert!(doc
            .set_attribute(body, "bad name", Some(Variant::Bool(true)))
            .is_err());
        doc.rename_attribute(body, "Team", "Side").unwrap();
        doc.set_attribute(body, "Speed", None).unwrap();
        doc.set_tags(body, &["Car".into(), "Drivable".into()])
            .unwrap();
        for format in [Format::Binary, Format::Xml] {
            let bytes = doc.encode(format).unwrap();
            let reopened = Document::open("p.rbxl", &bytes).unwrap();
            let body = find(&reopened, "Body");
            let instance = reopened.dom().get(body).unwrap();
            let attributes = instance.attributes();
            assert_eq!(
                attributes.keys().collect::<Vec<_>>(),
                ["Offset", "Side"],
                "{format:?}"
            );
            assert_eq!(attributes["Side"], Variant::String("Red".into()));
            assert_eq!(instance.tags(), ["Car", "Drivable"], "{format:?}");
        }
        doc.set_tags(body, &[]).unwrap();
        assert!(doc.dom().get(body).unwrap().tags().is_empty());
        doc.undo();
        assert_eq!(doc.dom().get(body).unwrap().tags(), ["Car", "Drivable"]);
    }

    #[test]
    fn saving_marks_clean_and_undo_past_it_is_dirty() {
        let mut doc = place();
        let body = find(&doc, "Body");
        doc.rename(body, "A").unwrap();
        let bytes = doc.encode(Format::Binary).unwrap();
        doc.mark_saved("p.rbxl", Format::Binary, bytes.len());
        assert!(!doc.is_dirty());
        doc.undo();
        assert!(doc.is_dirty());
        doc.redo();
        assert!(!doc.is_dirty());
        // A new change after undoing past the save loses the saved state.
        doc.undo();
        doc.rename(body, "B").unwrap();
        assert!(doc.is_dirty());
    }
}
