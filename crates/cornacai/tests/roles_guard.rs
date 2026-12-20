//! Cornacai draws in the theme's roles: no string in its sources names a
//! colour or asks for reverse video.

#[test]
fn the_app_names_roles_not_colours() {
    // Nothing is exempt: Cornacai has no table of colours of its own.
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = rich_intuituive::testing::colour_literals(&src, &[], true);
    assert!(
        found.is_empty(),
        "name a role (intuituive::design::Role) instead, or mark the line \
         `// roles-guard: allow (why)`:\n{}",
        found.join("\n")
    );
}
