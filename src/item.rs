use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Fish,
    Fossils,
    Plant,
    Mineral,
    Misc,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Fish => "Fish",
            Category::Fossils => "Fossils",
            Category::Plant => "Plants",
            Category::Mineral => "Minerals",
            Category::Misc => "Misc",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub category: Category,
    pub description: String,
}
