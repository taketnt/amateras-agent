#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    #[default]
    Interactive,
    BackgroundReview,
    Curator,
}
impl Origin {
    pub fn is_background_review(self) -> bool {
        matches!(self, Self::BackgroundReview)
    }
    pub fn automatic(self) -> bool {
        self != Self::Interactive
    }
}
