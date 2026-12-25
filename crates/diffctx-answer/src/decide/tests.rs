use diffctx_resolve::vocabulary::family::{Family, Group};

#[test]
fn a_file_belongs_to_the_group_of_its_extension() {
    let groups = [
        ("a.kt", Group::Jvm),
        ("A.java", Group::Jvm),
        ("A.scala", Group::Jvm),
        ("a.groovy", Group::Jvm),
        ("a.c", Group::Native),
        ("a.cpp", Group::Native),
        ("a.m", Group::Native),
        ("a.ts", Group::Web),
        ("a.js", Group::Web),
        ("a.vue", Group::Web),
        ("a.svelte", Group::Web),
        ("a.html", Group::Web),
        ("a.astro", Group::Web),
        ("a.py", Group::Family(Family::Python)),
        ("a.rs", Group::Family(Family::Rust)),
        ("values.yaml", Group::Family(Family::Config)),
        ("main.tf", Group::Family(Family::Terraform)),
        ("Dockerfile", Group::Family(Family::Dockerfile)),
        ("a.sh", Group::Family(Family::Shell)),
        ("a.swift", Group::Family(Family::Swift)),
        ("a.sql", Group::Family(Family::Sql)),
        ("a.rb", Group::Language("ruby")),
    ];
    for (path, group) in groups {
        assert_eq!(Group::of_name(path), Some(group), "{path}");
        assert!(group.has_path(path), "{path}");
    }
    assert_eq!(Group::of_name("LICENSE"), None);
}
