//! Noctiluca's own chrome draws in the theme's roles: no string in it
//! names a colour or asks for reverse video. A page's colours are content,
//! not chrome, and the files that carry them are listed.

#[test]
fn the_chrome_names_roles_not_colours() {
    // Page content and its pixels: colours here are the web page's.
    const CONTENT: [&str; 7] = [
        // The page model (and its tests) and its projection onto cells.
        "model",
        "layout.rs",
        // A page's meter and progress elements, drawn as cells of the page:
        // their span styles are parsed by the projection, not looked up in
        // the theme.
        "indicator.rs",
        // CSS colours and styles read from the page.
        "adapt.rs",
        // Pictures, video frames and the DevTools messages that carry them.
        "pictures.rs",
        "video.rs",
        "cdp.rs",
    ];
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let found = rich_intuituive::testing::colour_literals(&src, &CONTENT, true);
    assert!(
        found.is_empty(),
        "name a role (intuituive::design::Role) instead, or mark the line \
         `// roles-guard: allow (why)`:\n{}",
        found.join("\n")
    );
}
