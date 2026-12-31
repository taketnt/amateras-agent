/// Carry this immutable selection with each turn, independently of the executor thread.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Selection(Option<bool>);
impl Selection {
    pub fn for_groups(groups: Option<&crate::tools::registry::Names>) -> Self {
        Self(groups.map(|g| g.contains("kanban")))
    }
    pub fn kanban_toolset_requested(self) -> Option<bool> {
        self.0
    }
    pub fn scoped_kanban_toolset_selection<T>(
        self,
        toolsets: Option<&[&str]>,
        run: impl FnOnce(Self) -> T,
    ) -> T {
        run(Self(Some(
            toolsets.is_some_and(|entries| entries.contains(&"kanban")),
        )))
    }
}
#[test]
fn nested_selections_are_isolated() {
    let context = Selection::default();
    context.scoped_kanban_toolset_selection(Some(&["kanban"]), |outer| {
        outer.scoped_kanban_toolset_selection(None, |inner| {
            assert_eq!(inner.kanban_toolset_requested(), Some(false))
        });
        assert_eq!(outer.kanban_toolset_requested(), Some(true));
    });
    assert_eq!(context.kanban_toolset_requested(), None);
}
