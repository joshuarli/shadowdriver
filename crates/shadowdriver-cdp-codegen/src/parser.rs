use deser::Deserialize;
use deser::adapters::TryFromInto;

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct Protocol {
    pub version: Version,
    pub domains: Vec<Domain>,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct Version {
    pub major: String,
    pub minor: String,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct Domain {
    pub domain: String,
    #[deser(default)]
    pub description: Option<String>,
    #[deser(default)]
    pub experimental: bool,
    #[deser(default)]
    pub deprecated: bool,
    #[deser(default)]
    pub dependencies: Vec<String>,
    #[deser(default)]
    pub types: Vec<TypeDef>,
    #[deser(default)]
    pub commands: Vec<Command>,
    #[deser(default)]
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct TypeDef {
    pub id: String,
    #[deser(default)]
    pub description: Option<String>,
    #[deser(default)]
    pub experimental: bool,
    #[deser(default)]
    pub deprecated: bool,
    #[deser(rename = "type")]
    pub type_: Option<String>,
    #[deser(default)]
    pub properties: Vec<Property>,
    #[deser(default)]
    #[deser(rename = "enum")]
    pub enum_: Vec<String>,
    #[deser(default)]
    pub items: Option<Box<TypeRef>>,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct Command {
    pub name: String,
    #[deser(default)]
    pub description: Option<String>,
    #[deser(default)]
    pub redirect: Option<String>,
    #[deser(default)]
    pub experimental: bool,
    #[deser(default)]
    pub deprecated: bool,
    #[deser(default)]
    pub parameters: Vec<Property>,
    #[deser(default)]
    pub returns: Vec<Property>,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deny_unknown_fields)]
pub(crate) struct Event {
    pub name: String,
    #[deser(default)]
    pub description: Option<String>,
    #[deser(default)]
    pub experimental: bool,
    #[deser(default)]
    pub deprecated: bool,
    #[deser(default)]
    pub parameters: Vec<Property>,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deserialize_as = TryFromInto<RawProperty>)]
pub(crate) struct Property {
    pub name: String,
    pub description: Option<String>,
    pub optional: bool,
    pub experimental: bool,
    pub deprecated: bool,
    pub type_ref: TypeRef,
}

#[derive(Debug, Clone, Deserialize)]
#[deser(deserialize_as = TryFromInto<RawTypeRef>)]
pub(crate) enum TypeRef {
    Simple {
        type_: String,
        items: Option<Box<TypeRef>>,
        enum_: Vec<String>,
    },
    Ref {
        ref_: String,
    },
}

#[derive(Deserialize)]
#[deser(deny_unknown_fields)]
struct RawProperty {
    name: String,
    #[deser(default)]
    description: Option<String>,
    #[deser(default)]
    optional: bool,
    #[deser(default)]
    experimental: bool,
    #[deser(default)]
    deprecated: bool,
    #[deser(default, rename = "type")]
    type_: Option<String>,
    #[deser(default, rename = "$ref")]
    ref_: Option<String>,
    #[deser(default)]
    items: Option<Box<TypeRef>>,
    #[deser(default, rename = "enum")]
    enum_: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[deser(deny_unknown_fields)]
struct RawTypeRef {
    #[deser(default, rename = "type")]
    type_: Option<String>,
    #[deser(default, rename = "$ref")]
    ref_: Option<String>,
    #[deser(default)]
    items: Option<Box<TypeRef>>,
    #[deser(default, rename = "enum")]
    enum_: Option<Vec<String>>,
}

impl TryFrom<RawProperty> for Property {
    type Error = &'static str;

    fn try_from(raw: RawProperty) -> Result<Self, Self::Error> {
        let type_ref = decode_type_ref(raw.type_, raw.ref_, raw.items, raw.enum_)?;
        Ok(Self {
            name: raw.name,
            description: raw.description,
            optional: raw.optional,
            experimental: raw.experimental,
            deprecated: raw.deprecated,
            type_ref,
        })
    }
}

impl TryFrom<RawTypeRef> for TypeRef {
    type Error = &'static str;

    fn try_from(raw: RawTypeRef) -> Result<Self, Self::Error> {
        decode_type_ref(raw.type_, raw.ref_, raw.items, raw.enum_)
    }
}

fn decode_type_ref(
    type_: Option<String>,
    ref_: Option<String>,
    items: Option<Box<TypeRef>>,
    enum_: Option<Vec<String>>,
) -> Result<TypeRef, &'static str> {
    match (type_, ref_) {
        (Some(type_), None) => Ok(TypeRef::Simple {
            type_,
            items,
            enum_: enum_.unwrap_or_default(),
        }),
        (None, Some(ref_)) if items.is_none() && enum_.is_none() => Ok(TypeRef::Ref { ref_ }),
        (Some(_), Some(_)) => Err("schema cannot contain both `type` and `$ref`"),
        (None, Some(_)) => Err("`$ref` schema cannot contain `items` or `enum`"),
        (None, None) => Err("schema must contain exactly one of `type` or `$ref`"),
    }
}
