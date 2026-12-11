//! The Terraform resolver on real git repositories: every Terraform case of the
//! impact corpus read by the callers it expects, and the shapes of a module's
//! addresses. The expectations come from the case files and from reading each
//! fixture; nothing here runs diffctx or terraform to learn an answer.
//! The corpus judge is `resolve_corpus`.

mod resolve_corpus;
mod snapshot_fixture;

use diffctx_resolve::resolve::{Binding, Relation, TerraformResolver};
use resolve_corpus::{Lookup, Profile, Reading};

type Fixture = resolve_corpus::Fixture<TerraformResolver>;

const PROFILE: Profile<TerraformResolver> = Profile {
    lang: "terraform",
    // 22 cases, 9 of them assert nothing a resolver answers: a walk that lost
    // cases, or cases that all went idle, must not pass as green.
    min_cases: 22,
    min_green: 13,
    min_judged: 13,
    red: RED,
    open: TerraformResolver::open,
    reading: Reading {
        typed: false,
        declared: false,
        overloads: false,
        qualified: false,
        lookup: Lookup::Path,
    },
};

fn snapshot(files: &[(&str, &str)]) -> Fixture {
    resolve_corpus::snapshot(&PROFILE, files)
}

/// The Terraform cases the resolver cannot answer yet, each with the reason (held both
/// ways by `resolve_corpus::run`).
const RED: &[(&str, &str)] = &[];

#[test]
fn the_terraform_corpus_is_answered_as_the_list_says() {
    resolve_corpus::run(&PROFILE);
}

// ---- the shapes

#[test]
fn the_root_of_a_traversal_says_what_it_names() {
    let fx = snapshot(&[(
        "main.tf",
        "variable \"name\" {}\n\nlocals {\n  name = \"l\"\n}\n\nresource \"terraform_data\" \"name\" {\n  input = \"r\"\n}\n\ndata \"terraform_remote_state\" \"name\" {\n  backend = \"local\"\n}\n\noutput \"all\" {\n  value = [var.name, local.name, terraform_data.name.id, data.terraform_remote_state.name.outputs]\n}\n",
    )]);
    let site = 16;
    let read = |name: &str, nth: usize| {
        let found: Vec<&Binding> = fx
            .head
            .bindings()
            .iter()
            .filter(|b| b.name.as_str() == name && b.site.lines.0 == site)
            .collect();
        fx.lands(found[nth])
    };
    assert_eq!(read("name", 0), "main.tf::var.name");
    assert_eq!(read("name", 1), "main.tf::local.name");
    assert_eq!(read("name", 2), "main.tf::terraform_data.name");
    assert_eq!(read("name", 3), "main.tf::data.terraform_remote_state.name");
}

#[test]
fn a_module_is_a_directory_and_the_same_name_in_another_is_another_definition() {
    let fx = snapshot(&[
        (
            "main.tf",
            "variable \"region\" {}\n\noutput \"r\" {\n  value = var.region\n}\n",
        ),
        (
            "modules/net/main.tf",
            "variable \"region\" {}\n\noutput \"r\" {\n  value = var.region\n}\n",
        ),
        (
            "modules/net/more.tf",
            "output \"again\" {\n  value = var.region\n}\n",
        ),
        ("lone.tf", "output \"lost\" {\n  value = var.region\n}\n"),
    ]);
    assert_eq!(fx.lands_at("main.tf", "region", 4), "main.tf::var.region");
    assert_eq!(
        fx.lands_at("modules/net/main.tf", "region", 4),
        "modules/net/main.tf::var.region"
    );
    // A file of the same directory, though not the same file.
    assert_eq!(
        fx.lands_at("modules/net/more.tf", "region", 2),
        "modules/net/main.tf::var.region"
    );
    // `lone.tf` is in the root's directory: it reaches the root's variable.
    assert_eq!(fx.lands_at("lone.tf", "region", 2), "main.tf::var.region");
}

const CALLER: &str = "module \"net\" {\n  source = \"./modules/net\"\n  cidr   = \"10.0.0.0/16\"\n  gone   = 1\n}\n\nmodule \"reg\" {\n  source = \"hashicorp/consul/aws\"\n}\n\nmodule \"missing\" {\n  source = \"./modules/none\"\n}\n\nmodule \"dyn\" {\n  source = \"${path.module}/x\"\n}\n\noutput \"o\" {\n  value = [module.net.vpc, module.net.undeclared, module.reg.addr, module.missing.x, module.dyn.y, module.absent.z, module.net]\n}\n";
const NET: &str = "variable \"cidr\" {}\n\noutput \"vpc\" {\n  value = var.cidr\n}\n";

#[test]
fn a_module_call_reaches_its_directory_and_a_source_that_is_no_path_reaches_nothing() {
    // `modules/other` declares the same output and variable and no call sources it.
    let fx = snapshot(&[
        ("main.tf", CALLER),
        ("modules/net/main.tf", NET),
        ("modules/other/main.tf", NET),
    ]);
    let value = 20;
    assert_eq!(
        fx.lands_at("main.tf", "vpc", value),
        "modules/net/main.tf::output.vpc"
    );
    assert_eq!(
        fx.lands_at("main.tf", "undeclared", value),
        "unresolved(NoMember)"
    );
    assert_eq!(
        fx.lands_at("main.tf", "addr", value),
        "unresolved(External)"
    );
    assert_eq!(
        fx.lands_at("main.tf", "x", value),
        "unresolved(MissingModule)"
    );
    assert_eq!(fx.lands_at("main.tf", "y", value), "unresolved(Opaque)");
    assert_eq!(fx.lands_at("main.tf", "z", value), "unresolved(NoBinding)");
    // The call itself, read whole.
    assert_eq!(fx.lands_at("main.tf", "net", value), "main.tf::module.net");
}

#[test]
fn a_directory_no_call_sources_is_entered_from_outside() {
    let fx = snapshot(&[
        ("bare/main.tf", NET),
        (
            "state/main.tf",
            "terraform {\n  backend \"s3\" {}\n}\n\nvariable \"cidr\" {}\n",
        ),
        ("called/main.tf", NET),
        ("called/prod.tfvars", "cidr = \"10.0.0.0/16\"\n"),
        (
            "examples/basic/main.tf",
            "module \"root\" {\n  source = \"../..\"\n}\n",
        ),
        ("main.tf", "module \"net\" {\n  source = \"./called\"\n}\n"),
    ]);
    // fj#193: neither a backend nor a variable or lock file is needed; a module
    // published for other repositories keeps none of them.
    for file in ["bare/main.tf", "state/main.tf", "examples/basic/main.tf"] {
        assert!(fx.head.is_root(file), "{file}");
    }
    // The repository's root directory is the module a registry publishes, though
    // its own example calls it; a module only the repository calls is not.
    assert!(fx.head.is_root("main.tf"));
    assert!(!fx.head.is_root("called/main.tf"));
}

#[test]
fn an_argument_of_a_call_is_a_write_of_the_variable_of_the_called_module() {
    let fx = snapshot(&[
        ("main.tf", CALLER),
        ("modules/net/main.tf", NET),
        ("modules/other/main.tf", NET),
    ]);
    let written = fx.at("main.tf", "cidr", 3);
    assert_eq!(written.relation, Relation::Writes);
    assert_eq!(fx.lands(written), "modules/net/main.tf::var.cidr");
    assert_eq!(fx.lands_at("main.tf", "gone", 4), "unresolved(NoMember)");
}

#[test]
fn a_variable_file_writes_the_variable_of_its_directory() {
    let fx = snapshot(&[
        ("main.tf", "variable \"region\" {}\n"),
        ("terraform.tfvars", "region = \"eu\"\nmissing = 1\n"),
        ("modules/net/vars.tfvars", "region = \"us\"\n"),
    ]);
    let written = fx.at("terraform.tfvars", "region", 1);
    assert_eq!(written.relation, Relation::Writes);
    assert_eq!(fx.lands(written), "main.tf::var.region");
    assert_eq!(
        fx.lands_at("terraform.tfvars", "missing", 2),
        "unresolved(NoBinding)"
    );
    assert_eq!(
        fx.lands_at("modules/net/vars.tfvars", "region", 1),
        "unresolved(NoBinding)"
    );
}

#[test]
fn the_sources_outside_the_repository_are_counted() {
    let fx = snapshot(&[("main.tf", CALLER), ("modules/net/main.tf", NET)]);
    // The registry address, a local path that is missing, a computed one and a
    // local one are not outside: a registry module is no directory of this
    // repository.
    assert_eq!(fx.head.external_sources(), 0);
    let remote = snapshot(&[(
        "main.tf",
        "module \"a\" {\n  source = \"git::https://example.org/net.git\"\n}\n\nmodule \"b\" {\n  source = \"hashicorp/consul/aws\"\n}\n",
    )]);
    assert_eq!(remote.head.external_sources(), 1);
}
