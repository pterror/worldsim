//! The data store: a flecs world plus the name registry that lets data files, the protocol and other mods
//! address components, tags and relations by stable string names.
//!
//! Names are namespaced `"<mod id>:<Name>"`. A component type is registered once, by the mod that owns
//! it, together with its serde form; that form is what data files and the protocol read and write.

use flecs_ecs::prelude::*;
use flecs_ecs::sys;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};

/// An entity reference inside component data.
///
/// Serializes as the numeric entity id. In data files it may also be written as a def id string
/// (`"base:material/cotton"`, or `"material/cotton"` relative to the loading mod); the loader resolves it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Ent(pub u64);

impl Ent {
    pub const NONE: Ent = Ent(0);
    pub fn is_none(self) -> bool {
        self.0 == 0
    }
    pub fn view(self, world: &World) -> EntityView<'_> {
        world.entity_from_id(self.0)
    }
}

impl From<Entity> for Ent {
    fn from(e: Entity) -> Self {
        Ent(*e)
    }
}
impl From<Ent> for Entity {
    fn from(e: Ent) -> Self {
        Entity::new(e.0)
    }
}
impl<'a> From<EntityView<'a>> for Ent {
    fn from(e: EntityView<'a>) -> Self {
        Ent(*e.id())
    }
}

impl Serialize for Ent {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for Ent {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Id(u64),
            Def(String),
        }
        match Raw::deserialize(d)? {
            Raw::Id(id) => Ok(Ent(id)),
            Raw::Def(name) => from_string(&name).map_err(serde::de::Error::custom),
        }
    }
}

/// An entity reference given as a string. Outside data files that is an id in decimal, which is how an
/// `Ent` map key is written (JSON object keys are strings); in data files it is a def id.
fn from_string(s: &str) -> Result<Ent, String> {
    if RESOLVER.with(|r| r.get().is_none())
        && let Ok(id) = s.parse()
    {
        return Ok(Ent(id));
    }
    resolve_def(s)
}

thread_local! {
    /// The def table and mod namespace that string entity references resolve against. Set only for the
    /// duration of [`Defs::resolving`].
    static RESOLVER: Cell<Option<(*const Defs, *const str)>> = const { Cell::new(None) };
}

fn resolve_def(name: &str) -> Result<Ent, String> {
    RESOLVER.with(|r| match r.get() {
        None => Err(format!(
            "entity reference {name:?} given by name outside a context that resolves names"
        )),
        Some((defs, ns)) => {
            // SAFETY: both pointers are set by `Defs::resolving` and outlive its closure, which is the only
            // place this can run.
            let (defs, ns) = unsafe { (&*defs, &*ns) };
            let full = qualify(ns, name);
            defs.get(&full)
                .ok_or_else(|| format!("unknown def {full:?}"))
        }
    })
}

/// Makes `name` absolute: names without a `:` belong to namespace `ns`.
pub fn qualify(ns: &str, name: &str) -> String {
    if name.contains(':') || ns.is_empty() {
        name.to_string()
    } else {
        format!("{ns}:{name}")
    }
}

/// Stable ids of entities defined in data (`"town:place/park"`).
#[derive(Default)]
pub struct Defs {
    by_name: HashMap<String, Ent>,
    by_ent: HashMap<Ent, String>,
}

impl Defs {
    pub fn get(&self, name: &str) -> Option<Ent> {
        self.by_name.get(name).copied()
    }
    pub fn name_of(&self, e: Ent) -> Option<&str> {
        self.by_ent.get(&e).map(String::as_str)
    }
    pub(crate) fn insert(&mut self, name: String, e: Ent) {
        self.by_ent.insert(e, name.clone());
        self.by_name.insert(name, e);
    }
    pub(crate) fn remove_ent(&mut self, e: Ent) {
        if let Some(name) = self.by_ent.remove(&e) {
            self.by_name.remove(&name);
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, Ent)> {
        self.by_name.iter().map(|(k, v)| (k.as_str(), *v))
    }

    /// Runs `f` with string entity references resolving against these defs, relative to namespace `ns`.
    pub fn resolving<R>(&self, ns: &str, f: impl FnOnce() -> R) -> R {
        struct Reset(Option<(*const Defs, *const str)>);
        impl Drop for Reset {
            fn drop(&mut self) {
                RESOLVER.with(|r| r.set(self.0));
            }
        }
        let _reset =
            Reset(RESOLVER.with(|r| r.replace(Some((self as *const Defs, ns as *const str)))));
        f()
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Has data, with a serde form.
    Component,
    /// No data; present or absent.
    Tag,
    /// Used as the first element of a pair `(relation, target)`.
    Relation,
}

type GetJson = fn(&World, Entity) -> Option<Value>;
type SetJson = fn(&World, Entity, Value) -> Result<(), String>;
type WriteValue = fn(&World, Entity, &mut dyn Write) -> Result<(), String>;
type ReadValue = fn(&World, Entity, &mut Input<'_>) -> Result<(), String>;

/// A saved world being read: a stream of JSON values.
pub type Input<'a> = serde_json::Deserializer<serde_json::de::IoRead<&'a mut dyn Read>>;

pub struct Info {
    pub name: String,
    pub id: u64,
    pub kind: Kind,
    get: Option<GetJson>,
    set: Option<SetJson>,
    write: Option<WriteValue>,
    read: Option<ReadValue>,
}

impl Info {
    /// Writes the entity's own value of this component as JSON.
    pub(crate) fn write(
        &self,
        world: &World,
        e: Entity,
        out: &mut dyn Write,
    ) -> Result<(), String> {
        (self.write.ok_or("not a component")?)(world, e, out)
    }

    /// Reads a value of this component from `input` and sets it on the entity.
    pub(crate) fn read(
        &self,
        world: &World,
        e: Entity,
        input: &mut Input<'_>,
    ) -> Result<(), String> {
        (self.read.ok_or("not a component")?)(world, e, input)
    }
}

/// Registry of named components, tags and relations.
#[derive(Default)]
pub struct Names {
    infos: Vec<Info>,
    by_name: HashMap<String, usize>,
    by_id: HashMap<u64, usize>,
}

fn get_json<T>(world: &World, e: Entity) -> Option<Value>
where
    T: ComponentId + DataComponent + Serialize,
{
    world
        .entity_from_id(e)
        .try_get::<Option<&T>>(|t| t.map(|t| serde_json::to_value(t).ok()))?
        .flatten()
}

fn write_value<T>(world: &World, e: Entity, out: &mut dyn Write) -> Result<(), String>
where
    T: ComponentId + DataComponent + Serialize,
{
    world
        .entity_from_id(e)
        .try_get::<Option<&T>>(|t| {
            t.map(|t| serde_json::to_writer(out, t).map_err(|err| err.to_string()))
        })
        .flatten()
        .unwrap_or_else(|| Err("component missing".into()))
}

fn read_value<T>(world: &World, e: Entity, input: &mut Input<'_>) -> Result<(), String>
where
    T: ComponentId + DataComponent + ComponentType<flecs_ecs::core::Struct> + DeserializeOwned,
{
    let value = T::deserialize(input).map_err(|err| err.to_string())?;
    set_owned(world.entity_from_id(e), value);
    Ok(())
}

fn set_json<T>(world: &World, e: Entity, v: Value) -> Result<(), String>
where
    T: ComponentId + DataComponent + ComponentType<flecs_ecs::core::Struct> + DeserializeOwned,
{
    let value: T = serde_json::from_value(v).map_err(|err| err.to_string())?;
    set_owned(world.entity_from_id(e), value);
    Ok(())
}

/// A value changed through shared access: for state in a singleton that changes where only `&Sim` or
/// `&World` is at hand (flecs observers, reads that tidy up). Components must be `Sync`, so this is a lock
/// rather than a `RefCell`; the simulation runs on one thread, so nothing contends for it. Saved as the
/// value it holds.
#[derive(Default, Debug)]
pub struct Shared<T>(std::sync::Mutex<T>);

impl<T> Shared<T> {
    pub fn new(value: T) -> Self {
        Shared(std::sync::Mutex::new(value))
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<T: Clone> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared::new(self.lock().clone())
    }
}

impl<T: Serialize> Serialize for Shared<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.lock().serialize(s)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Shared<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(Shared::new)
    }
}

/// The world's value of a singleton (see [`crate::Sim::singleton`]), for code that has the world but no
/// `Sim` (flecs observers).
pub fn singleton_in<T: ComponentId + DataComponent>(world: &World) -> Option<&T> {
    let id = T::entity_id(world);
    // SAFETY: the pointer is to T's value on its own entity, the only row of its table (see
    // `Sim::singleton`). It stays valid until a component is added to or removed from that entity, which
    // only registration and restoring a save do, both with `&mut Sim`.
    let p = unsafe { sys::ecs_get_id(world.ptr_mut(), id, id) } as *const T;
    (!p.is_null()).then(|| unsafe { &*p })
}

/// Sets a component on an entity, overriding an inherited value if there is one. Plain `set` aborts in
/// flecs_ecs 0.2 when the entity has the component only through `is_a` (a component with the `Inherit`
/// trait), so use this wherever the entity may be an instance of a prefab.
pub fn set_owned<T>(view: EntityView, value: T)
where
    T: ComponentId + DataComponent + ComponentType<flecs_ecs::core::Struct>,
{
    let id = T::entity_id(view.world());
    if view.has(id) && !view.owns(id) {
        view.add(id);
    }
    view.set(value);
}

impl Names {
    fn insert(&mut self, info: Info) -> Result<u64, String> {
        if let Some(&i) = self.by_name.get(&info.name) {
            if self.infos[i].id == info.id {
                return Ok(info.id);
            }
            return Err(format!("name {:?} is already registered", info.name));
        }
        let id = info.id;
        self.by_name.insert(info.name.clone(), self.infos.len());
        self.by_id.insert(id, self.infos.len());
        self.infos.push(info);
        Ok(id)
    }

    pub(crate) fn component<T>(&mut self, world: &World, name: &str) -> Result<u64, String>
    where
        T: ComponentId
            + DataComponent
            + ComponentType<flecs_ecs::core::Struct>
            + Serialize
            + DeserializeOwned
            + Default
            + 'static,
    {
        let id = *world.component::<T>().id();
        if std::mem::needs_drop::<T>() {
            fix_move_hooks::<T>(world, id);
        }
        self.insert(Info {
            name: name.into(),
            id,
            kind: Kind::Component,
            get: Some(get_json::<T>),
            set: Some(set_json::<T>),
            write: Some(write_value::<T>),
            read: Some(read_value::<T>),
        })
    }

    pub(crate) fn typed_tag<T: ComponentId>(
        &mut self,
        world: &World,
        name: &str,
        kind: Kind,
    ) -> Result<u64, String> {
        let id = *world.component::<T>().id();
        self.insert(Info {
            name: name.into(),
            id,
            kind,
            get: None,
            set: None,
            write: None,
            read: None,
        })
    }

    /// A tag or relation that exists only at runtime: no Rust type, just a flecs entity used as an id.
    pub(crate) fn runtime(&mut self, world: &World, name: &str, kind: Kind) -> Result<u64, String> {
        if let Some(&i) = self.by_name.get(name) {
            let info = &self.infos[i];
            return if info.kind == kind {
                Ok(info.id)
            } else {
                Err(format!("{name:?} is a {:?}, not a {kind:?}", info.kind))
            };
        }
        let id = *world.entity().id();
        self.insert(Info {
            name: name.into(),
            id,
            kind,
            get: None,
            set: None,
            write: None,
            read: None,
        })
    }

    /// Re-enters a tag or relation declared at runtime under the id it had in a saved world.
    pub(crate) fn restore_runtime(
        &mut self,
        name: &str,
        kind: Kind,
        id: u64,
    ) -> Result<(), String> {
        self.insert(Info {
            name: name.into(),
            id,
            kind,
            get: None,
            set: None,
            write: None,
            read: None,
        })
        .map(|_| ())
    }

    pub fn len(&self) -> usize {
        self.infos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.infos.is_empty()
    }

    pub fn by_name(&self, name: &str) -> Option<&Info> {
        self.by_name.get(name).map(|&i| &self.infos[i])
    }
    pub fn by_id(&self, id: u64) -> Option<&Info> {
        self.by_id.get(&id).map(|&i| &self.infos[i])
    }
    pub fn id(&self, name: &str) -> Option<u64> {
        self.by_name(name).map(|i| i.id)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Info> {
        self.infos.iter()
    }

    /// Sets a named component (from its serde form) or adds a named tag on `e`.
    pub fn set_json(&self, world: &World, e: Entity, name: &str, v: Value) -> Result<(), String> {
        let info = self
            .by_name(name)
            .ok_or_else(|| format!("unknown component {name:?}"))?;
        match (info.kind, info.set) {
            (Kind::Component, Some(set)) => {
                set(world, e, v).map_err(|err| format!("{name}: {err}"))
            }
            (Kind::Tag, _) => {
                world.entity_from_id(e).add(info.id);
                Ok(())
            }
            _ => Err(format!("{name:?} is a relation; set it as a pair")),
        }
    }

    pub fn get_json(&self, world: &World, e: Entity, name: &str) -> Option<Value> {
        let info = self.by_name(name)?;
        match info.kind {
            Kind::Component => (info.get?)(world, e),
            Kind::Tag => world
                .entity_from_id(e)
                .has(info.id)
                .then_some(Value::Bool(true)),
            Kind::Relation => None,
        }
    }

    /// Everything registered by name on `e`: `{ "components": {name: value | true}, "relations": [[name, target]] }`,
    /// plus `"inherited": [names]` for those it has only through its kind (`is_a`).
    /// Unnamed ids (flecs internals, unregistered types) are left out.
    pub fn entity_json(&self, world: &World, e: Entity) -> Value {
        let view = world.entity_from_id(e);
        let mut ids = Vec::new();
        view.each_component(|id| {
            if id.is_pair() {
                ids.push((Some(*id.second_id().id()), *id.first_id().id()));
            } else {
                ids.push((None, *id.entity_view().id()));
            }
        });
        let mut comps = serde_json::Map::new();
        let mut rels = Vec::new();
        for (pair_target, id) in ids {
            if let Some(second) = pair_target {
                if let Some(info) = self.by_id(id) {
                    rels.push(Value::Array(vec![
                        Value::String(info.name.clone()),
                        Value::from(second),
                    ]));
                }
            } else if let Some(info) = self.by_id(id) {
                let v = match info.kind {
                    Kind::Component => info.get.and_then(|g| g(world, e)),
                    Kind::Tag => Some(Value::Bool(true)),
                    Kind::Relation => None,
                };
                if let Some(v) = v {
                    comps.insert(info.name.clone(), v);
                }
            }
        }
        // Relations that don't fragment tables are not in the entity's type.
        for info in self.infos.iter().filter(|i| i.kind == Kind::Relation) {
            if !world
                .entity_from_id(info.id)
                .has(flecs::DontFragment::ID)
            {
                continue;
            }
            let mut i = 0;
            while let Some(t) = view.target(info.id, i) {
                rels.push(Value::Array(vec![
                    Value::String(info.name.clone()),
                    Value::from(*t.id()),
                ]));
                i += 1;
            }
        }
        // Inherited (IsA) components and tags are shared with the prefab and readable through the instance.
        let mut inherited = Vec::new();
        for info in &self.infos {
            if info.kind == Kind::Relation || comps.contains_key(&info.name) || !view.has(info.id) {
                continue;
            }
            let v = match info.kind {
                Kind::Component => info.get.and_then(|g| g(world, e)),
                _ => Some(Value::Bool(true)),
            };
            if let Some(v) = v {
                comps.insert(info.name.clone(), v);
                inherited.push(Value::String(info.name.clone()));
            }
        }
        let mut out = serde_json::json!({ "components": comps, "relations": rels });
        if !inherited.is_empty() {
            out["inherited"] = Value::Array(inherited);
        }
        out
    }
}

// Move hooks for components that own heap memory.
//
// flecs_ecs 0.2.2 registers only a destructive move (`ctor_move_dtor`) for Rust types. flecs then has no
// non-destructive move, so when an entity that is not the last row of its table loses a component, the
// table's last row is moved over the vacated row without destroying the value still there: every
// component owning a `String` or `Vec` leaked whenever another entity shared its table. These hooks give
// flecs the move semantics it expects from C++: a moved-from value is left valid (as `T::default()`), and
// move-assignment drops what it overwrites.

/// Move-construct: `dst` is uninitialised; `src` is left holding `T::default()`.
unsafe extern "C-unwind" fn move_ctor<T: Default>(
    dst: *mut c_void,
    src: *mut c_void,
    count: i32,
    _: *const sys::ecs_type_info_t,
) {
    let (dst, src) = (dst as *mut T, src as *mut T);
    for i in 0..count as usize {
        // SAFETY: flecs passes `count` values of T (this is T's hook): uninitialised at `dst`, live at `src`.
        unsafe {
            dst.add(i)
                .write(std::ptr::replace(src.add(i), T::default()))
        };
    }
}

/// Move-assign: both live; `dst`'s old value is dropped and `src` is left holding `T::default()`.
unsafe extern "C-unwind" fn move_assign<T: Default>(
    dst: *mut c_void,
    src: *mut c_void,
    count: i32,
    _: *const sys::ecs_type_info_t,
) {
    let (dst, src) = (dst as *mut T, src as *mut T);
    for i in 0..count as usize {
        // SAFETY: both live values of T.
        unsafe { *dst.add(i) = std::ptr::replace(src.add(i), T::default()) };
    }
}

/// Move-assign, then destroy the source: both live; afterwards `dst` holds `src`'s value and `src` is
/// uninitialised.
unsafe extern "C-unwind" fn move_dtor<T>(
    dst: *mut c_void,
    src: *mut c_void,
    count: i32,
    _: *const sys::ecs_type_info_t,
) {
    let (dst, src) = (dst as *mut T, src as *mut T);
    for i in 0..count as usize {
        // SAFETY: both live values of T; flecs treats `src` as uninitialised afterwards.
        unsafe { *dst.add(i) = src.add(i).read() };
    }
}

fn fix_move_hooks<T: Default>(world: &World, id: u64) {
    // SAFETY: flecs C API calls on a live world. The component was just registered, so no table holds it
    // yet, which `ecs_set_hooks_id` requires.
    unsafe {
        let current = sys::ecs_get_hooks_id(world.ptr_mut(), id);
        if current.is_null() {
            return;
        }
        let mut hooks = *current;
        hooks.move_ctor = Some(move_ctor::<T>);
        hooks.move_ = Some(move_assign::<T>);
        hooks.move_dtor = Some(move_dtor::<T>);
        sys::ecs_set_hooks_id(world.ptr_mut(), id, &hooks);
    }
}
