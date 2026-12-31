//! A small, made-up store for tests and demos: two system generations, a
//! profile, a build result, a running program and some garbage paths.

use crate::load::Loaded;
use crate::roots::{Context, Root, classify};
use crate::store::{RawPath, Snapshot};
use crate::system::System;

fn name(c: char, n: &str) -> String {
    format!("{}-{n}", c.to_string().repeat(32))
}

fn path(c: char, n: &str, size: u64, refs: &[(char, &str)]) -> RawPath {
    RawPath {
        came_from: Default::default(),
        name: name(c, n),
        nar_size: size,
        registration_time: 1_700_000_000,
        deriver: None,
        references: refs.iter().map(|&(c, n)| name(c, n)).collect(),
    }
}

fn root(link: &str, c: char, n: &str) -> Root {
    classify(
        link,
        format!("/nix/store/{}", name(c, n)),
        &Context::default(),
    )
}

pub fn system() -> System {
    System {
        os: "linux".into(),
        nixos: true,
        nix_version: Some("2.31.5".into()),
        nix_command_enabled: true,
        flakes_enabled: true,
        keep_derivations: true,
        keep_outputs: false,
        auto_optimise_store: false,
        store_optimised: false,
        is_root: false,
        current_system: Some(format!("/nix/store/{}", name('b', "nixos-system-2"))),
        booted_system: Some(format!("/nix/store/{}", name('a', "nixos-system-1"))),
        reboot_pending: false,
        boot: None,
        menu_behind: false,
        store: None,
        notes: vec![],
    }
}

pub fn loaded() -> Loaded {
    with_roots(vec![])
}

/// The same, with one more system generation: the oldest, and the only
/// thing that keeps python.
pub fn with_old_generation() -> Loaded {
    let link = "/nix/var/nix/profiles/system-0-link";
    with_roots(vec![root(link, 'd', "python3-3.13.12")])
}

/// The oldest system generation, also kept by a `result` link in a
/// project.
pub fn with_old_generation_and_a_result() -> Loaded {
    with_roots(vec![
        root(
            "/nix/var/nix/profiles/system-0-link",
            'd',
            "python3-3.13.12",
        ),
        root("/homes/alice/proj/result", 'd', "python3-3.13.12"),
    ])
}

/// The same, with the oldest system generation twice.
pub fn with_twins() -> Loaded {
    let link = "/nix/var/nix/profiles/system-0-link";
    with_roots(vec![root(link, 'a', "nixos-system-1")])
}

/// The same, with your profile both where Nix keeps it now and where it
/// used to.
pub fn with_two_profiles() -> Loaded {
    let ctx = Context {
        home: Some("/homes/me".into()),
        read_proc: false,
        ..Default::default()
    };
    let at = |link: &str, c: char, n: &str| {
        let target = format!("/nix/store/{}", name(c, n));
        crate::roots::classify(link, target, &ctx)
    };
    with_roots(vec![
        at(
            "/homes/me/.local/state/nix/profiles/profile-3-link",
            'p',
            "user-environment",
        ),
        Root {
            kind: crate::roots::RootKind::ProfileGeneration {
                profile: "your profile".into(),
                generation: 3,
            },
            ..at(
                "/nix/var/nix/profiles/per-user/alice/profile-3-link",
                'r',
                "ripgrep-14.1.1",
            )
        },
    ])
}

/// The running system's firefox (146) also kept by a `result`.
pub fn with_firefox_kept_by_a_result() -> Loaded {
    with_roots(vec![root("/homes/alice/ff/result", 'n', "firefox-146.0")])
}

/// A profile of yours besides your default one, `bench`, at two
/// generations; the one in use (gcc) is also kept by a `result`.
pub fn with_a_profile_of_its_own() -> Loaded {
    let at = "/homes/alice/.local/state/nix/profiles";
    let mut l = with_roots(vec![
        root(&format!("{at}/bench-1-link"), 'd', "python3-3.13.12"),
        Root {
            current: true,
            ..root(&format!("{at}/bench-2-link"), 'e', "gcc-15.3.0")
        },
        root("/homes/alice/trek/huge", 'e', "gcc-15.3.0"),
    ]);
    l.ctx.home = Some("/homes/alice".into());
    l
}

/// Two old system generations that share python, and nothing booted.
pub fn with_shared_generations() -> Loaded {
    const OLD: [&str; 2] = [
        "nixos-system-pc-25.11.20260103.abc",
        "nixos-system-pc2-25.11.20260103.abc",
    ];
    let python = [('d', "python3-3.13.12")];
    build(
        vec![
            path('x', OLD[0], 10_000, &python),
            path('y', OLD[1], 10_000, &python),
        ],
        vec![
            root("/nix/var/nix/profiles/system-0-link", 'x', OLD[0]),
            root("/nix/var/nix/profiles/system-1-link", 'y', OLD[1]),
        ],
        |r| r.link.contains("system-1-link") || r.link.contains("booted"),
    )
}

/// An old generation booted into one of its specialisations: the booted
/// system is the specialisation, which the generation holds.
pub fn with_a_specialisation() -> Loaded {
    const OLD: &str = "nixos-system-pc-25.11.20260103.abc";
    const GAMING: &str = "nixos-system-pc-gaming-25.11.20260103.abc";
    build(
        vec![
            path('s', GAMING, 10_000, &[]),
            path('x', OLD, 10_000, &[('s', GAMING)]),
        ],
        vec![
            root("/nix/var/nix/profiles/system-0-link", 'x', OLD),
            root("/run/booted-system", 's', GAMING),
        ],
        |r| r.link.contains("system-1-link") || r.link == "/run/booted-system",
    )
}

/// An older generation, 1, chosen in the boot menu: it was booted and
/// runs, while the profile still points to 2, which starts by default.
pub fn started_older_from_the_menu() -> Loaded {
    let mut two = root("/nix/var/nix/profiles/system-2-link", 'b', "nixos-system-2");
    two.current = true;
    let mut l = build(
        vec![],
        vec![root("/run/current-system", 'a', "nixos-system-1"), two],
        |r| r.link == "/run/current-system" || r.link.ends_with("system-2-link"),
    );
    l.system.current_system = l.system.booted_system.clone();
    l
}

/// What `nixos-rebuild boot` leaves: the system profile points to a new
/// generation, 3, while 2 runs (and 1 was booted).
pub fn after_boot() -> Loaded {
    const NEW: &str = "nixos-system-3";
    let mut new = root("/nix/var/nix/profiles/system-3-link", 'h', NEW);
    new.current = true;
    let firefox = [('g', "glibc-2.40"), ('n', "firefox-146.0")];
    build(vec![path('h', NEW, 10_000, &firefox)], vec![new], |_| false)
}

/// After going back: system generations 0 to 4, with the profile back at 2
/// (which starts next) while 4 runs and 1 was booted. 3 is newer than the
/// one in use, 0 older.
pub fn rolled_back() -> Loaded {
    let generation = |n: u32, c: char| {
        let name = format!("nixos-system-{n}");
        let link = format!("/nix/var/nix/profiles/system-{n}-link");
        (
            path(c, &name, 10_000, &[('g', "glibc-2.40")]),
            root(&link, c, &name),
        )
    };
    let ((p0, r0), (p3, r3), (p4, r4)) =
        (generation(0, 'i'), generation(3, 'j'), generation(4, 'k'));
    let l = build(vec![p0, p3, p4], vec![r0, r3, r4], |r| {
        r.link == "/run/current-system"
    });
    let mut roots = l.roots;
    for r in &mut roots {
        r.current = r.link == "/nix/var/nix/profiles/system-2-link";
    }
    roots.push(root("/run/current-system", 'k', "nixos-system-4"));
    let mut system = system();
    system.current_system = Some(format!("/nix/store/{}", name('k', "nixos-system-4")));
    Loaded::from_parts(l.snapshot, roots, system)
}

/// The same, with one more root at `link` (a profile's generation, a
/// result), the only thing that keeps python.
pub fn with_root_at(link: &str) -> Loaded {
    with_roots(vec![root(link, 'd', "python3-3.13.12")])
}

/// A `nixos-rebuild build` then a switch: ./result is the running system,
/// a build result listed as a system generation.
pub fn with_a_result_of_the_running_system() -> Loaded {
    with_roots(vec![root(
        "/homes/alice/nixos/result",
        'b',
        "nixos-system-2",
    )])
}

/// What a build does to the roots: hundreds in use, and one of yours that
/// keeps less than any of them.
pub fn with_a_busy_nix() -> Loaded {
    let busy = |i: usize| format!("busy-{i}");
    let mut paths = Vec::new();
    let mut roots = Vec::new();
    for i in 0..600 {
        let mut p = path('x', &busy(i), 10_000, &[]);
        p.name = format!("{i:0>32}-{}", busy(i));
        let mut r = root("{censored}", 'x', &busy(i));
        r.target = format!("/nix/store/{}", p.name);
        paths.push(p);
        roots.push(r);
    }
    paths.push(path('t', "tiny-1.0", 10, &[]));
    roots.push(root("/homes/alice/tiny/result", 't', "tiny-1.0"));
    build(paths, roots, |_| false)
}

/// The same, with a build result whose recipe is kept (keep-derivations):
/// the recipe refers to two patches. One is reached only through it; the
/// other also through a longer chain of references from the result.
pub fn with_a_recipe() -> Loaded {
    let roots = vec![root("/homes/alice/hello/result", 'h', "hello-2.12")];
    build(recipe_paths(), roots, |_| false)
}

/// The same hello as the system that's running, whose recipe Nix keeps
/// (keep-derivations) though the system doesn't use it.
pub fn running_with_its_recipe() -> Loaded {
    let roots = vec![root("/run/current-system", 'h', "hello-2.12")];
    build(recipe_paths(), roots, |r| r.link == "/run/current-system")
}

fn recipe_paths() -> Vec<RawPath> {
    let mut hello = path(
        'h',
        "hello-2.12",
        500_000,
        &[('g', "glibc-2.40"), ('w', "hello-share")],
    );
    hello.deriver = Some(name('y', "hello-2.12.drv"));
    vec![
        hello,
        path(
            'y',
            "hello-2.12.drv",
            3_000,
            &[('z', "hello-fix.patch"), ('q', "hello-doc.patch")],
        ),
        path('z', "hello-fix.patch", 1_000, &[]),
        path('w', "hello-share", 1_000, &[('v', "hello-data")]),
        path('v', "hello-data", 1_000, &[('q', "hello-doc.patch")]),
        path('q', "hello-doc.patch", 1_000, &[]),
    ]
}

/// The same, with a result that keeps parts of packages (a manual, a
/// library, a terminal's description), one package's program, and a Python
/// library; and one of those packages itself, as garbage.
pub fn with_parts() -> Loaded {
    let parts = [
        ('f', "ghostty-1.3.1-terminfo"),
        ('i', "ghostty-1.3.1-man"),
        ('j', "gcc-14.3.0-lib"),
        ('l', "gcc-14.3.0-libgcc"),
        ('m', "curl-8.20.0-bin"),
        ('p', "curl-8.20.0-man"),
        ('u', "python3.14-numpy-2.5.4"),
    ];
    let mut paths: Vec<RawPath> = parts.iter().map(|&(c, n)| path(c, n, 1_000, &[])).collect();
    paths.push(path('1', "parts-env", 1_000, &parts));
    // Left behind, as garbage: gcc itself.
    paths.push(path('2', "gcc-14.3.0", 1_000, &[]));
    let roots = vec![root("/homes/alice/parts/result", '1', "parts-env")];
    build(paths, roots, |_| false)
}

/// The same, running a system that has curl by its program alone
/// (`curl-8.20.0-bin`), with curl itself left behind as garbage.
pub fn with_a_side_output() -> Loaded {
    let paths = vec![
        path('m', "curl-8.20.0-bin", 1_000, &[]),
        path('2', "curl-8.20.0", 1_000, &[]),
        path('q', "nixos-system-3", 10_000, &[('m', "curl-8.20.0-bin")]),
    ];
    let running = root("/run/current-system", 'q', "nixos-system-3");
    build(paths, vec![running], |r| r.link == "/run/current-system")
}

/// The same, with twins left behind as garbage, that the name `curl`
/// matches too: two of its libraries, and two of curl itself.
pub fn with_a_side_output_and_twins() -> Loaded {
    let paths = vec![
        path('m', "curl-8.20.0-bin", 1_000, &[]),
        path('2', "curl-8.20.0", 1_000, &[]),
        path('5', "curl-8.20.0", 1_000, &[]),
        path('3', "curl-8.20.0-lib", 1_000, &[]),
        path('4', "curl-8.20.0-lib", 1_000, &[]),
        path('q', "nixos-system-3", 10_000, &[('m', "curl-8.20.0-bin")]),
    ];
    let running = root("/run/current-system", 'q', "nixos-system-3");
    build(paths, vec![running], |r| r.link == "/run/current-system")
}

/// The same, with a system that needs a perl module whose twin is
/// garbage: a name once in the system's list, twice in the store, and too
/// long for a narrow inspector to give its store path one line.
pub fn with_a_twin_in_use() -> Loaded {
    let perl = "perl5.40.0-libwww-perl-6.72";
    let paths = vec![
        path('2', perl, 1_000, &[]),
        path('5', perl, 1_000, &[]),
        path('q', "nixos-system-3", 10_000, &[('2', perl)]),
    ];
    let running = root("/run/current-system", 'q', "nixos-system-3");
    build(paths, vec![running], |r| r.link == "/run/current-system")
}

/// A running system with two versions of one library, each needed by its
/// own program: the name `openssl` alone is either. And two paths of one
/// name, one needing the other (as nix's outputs).
pub fn with_two_versions_of_a_library() -> Loaded {
    let paths = vec![
        path('2', "openssl-3.0.15", 1_000, &[]),
        path('5', "openssl-3.4.1", 1_000, &[]),
        path('a', "curl-8.20.0", 1_000, &[('2', "openssl-3.0.15")]),
        path('b', "wget-1.25.0", 1_000, &[('5', "openssl-3.4.1")]),
        path('e', "nix-2.35.4", 1_000, &[]),
        path('c', "nix-2.35.4", 1_000, &[('e', "nix-2.35.4")]),
        path(
            'q',
            "nixos-system-3",
            10_000,
            &[
                ('a', "curl-8.20.0"),
                ('b', "wget-1.25.0"),
                ('c', "nix-2.35.4"),
            ],
        ),
    ];
    let running = root("/run/current-system", 'q', "nixos-system-3");
    build(paths, vec![running], |r| r.link == "/run/current-system")
}

/// The same, with the recipes of packages that aren't here, left behind as
/// garbage: one with a name too long for its column.
pub fn with_a_lone_recipe() -> Loaded {
    let paths = vec![
        path('3', "vimpager-2.06.drv", 3_000, &[]),
        path('4', "xdg-desktop-portal-hyprland-1.3.11.drv", 3_000, &[]),
    ];
    build(paths, vec![], |_| false)
}

/// `l`'s store read again, its paths numbered backwards: what a reload
/// after a gc does to every path's id, but nothing else.
pub fn read_again(l: &Loaded) -> Loaded {
    let s = &l.snapshot;
    let raw = (0..s.len() as u32)
        .rev()
        .map(|v| RawPath {
            came_from: s.came_from(v).clone(),
            name: s.base_name(v).to_string(),
            nar_size: s.nar_size[v as usize],
            registration_time: s.registration_time[v as usize],
            deriver: None,
            references: (s.refs.succ(v).iter())
                .map(|&r| s.base_name(r).to_string())
                .collect(),
        })
        .collect();
    let snap = Snapshot::from_raw(raw, &[]);
    Loaded::from_parts(snap, l.roots.clone(), l.system.clone())
}

fn with_roots(more: Vec<Root>) -> Loaded {
    build(vec![], more, |_| false)
}

/// The store with more paths and roots, and without some of its own roots.
fn build(paths: Vec<RawPath>, more: Vec<Root>, without: fn(&Root) -> bool) -> Loaded {
    let snap = Snapshot::from_raw(
        [
            path(
                'a',
                "nixos-system-1",
                10_000,
                &[('g', "glibc-2.40"), ('o', "firefox-145.0")],
            ),
            path(
                'b',
                "nixos-system-2",
                10_000,
                &[('g', "glibc-2.40"), ('n', "firefox-146.0")],
            ),
            path('o', "firefox-145.0", 250_000_000, &[('g', "glibc-2.40")]),
            path('n', "firefox-146.0", 260_000_000, &[('g', "glibc-2.40")]),
            path('g', "glibc-2.40", 30_000_000, &[]),
            path(
                'p',
                "user-environment",
                5_000,
                &[('g', "glibc-2.40"), ('r', "ripgrep-14.1.1")],
            ),
            path('r', "ripgrep-14.1.1", 6_000_000, &[]),
            path('c', "cowsay-3.8.4", 120_000, &[('g', "glibc-2.40")]),
            path('d', "python3-3.13.12", 110_000_000, &[]),
            path('e', "gcc-15.3.0", 300_000_000, &[('g', "glibc-2.40")]),
        ]
        .into_iter()
        .chain(paths)
        .collect(),
        &[],
    );
    let mut roots = vec![
        root("/nix/var/nix/profiles/system-1-link", 'a', "nixos-system-1"),
        root("/nix/var/nix/profiles/system-2-link", 'b', "nixos-system-2"),
        root("/run/current-system", 'b', "nixos-system-2"),
        root("/run/booted-system", 'a', "nixos-system-1"),
        root(
            "/homes/alice/.local/state/nix/profiles/profile-7-link",
            'p',
            "user-environment",
        ),
        root("/homes/alice/src/moo/result", 'c', "cowsay-3.8.4"),
        root("{censored}", 'g', "glibc-2.40"),
    ];
    roots.retain(|r| !without(r));
    roots.extend(more);
    Loaded::from_parts(snap, roots, system())
}

/// A folder for a test's own files, as a user's would be: the temporary
/// folder, unless that is in /nix, where nix-trek takes nothing for
/// anybody's own (Nix's build sandbox on a Mac has it in
/// /nix/var/nix/builds). Then /private/tmp, which that sandbox lets a
/// build write to.
pub fn scratch(tag: &str) -> std::path::PathBuf {
    let tmp = std::env::temp_dir();
    let tmp = match (tmp.starts_with("/nix"), cfg!(target_os = "macos")) {
        (true, true) => std::path::PathBuf::from("/private/tmp"),
        (true, false) => std::path::PathBuf::from("/tmp"),
        (false, _) => tmp,
    };
    tmp.join(format!("trek-{tag}-{}", std::process::id()))
}

/// `scratch`, made, as its real path, when it can pass for a folder only
/// you can change, as nix-trek wants of a project's before a cleanup may
/// take its link. `None` only where `/` isn't root's, as in Nix's build
/// sandbox on Linux: there no folder can pass. Anywhere else a refusal
/// fails the test: `removable` decides, so skipping would hide it refusing
/// every folder, and with it every test that takes a link.
pub fn owned_scratch(tag: &str) -> Option<std::path::PathBuf> {
    let dir = scratch(tag);
    std::fs::create_dir_all(&dir).ok()?;
    let dir = std::fs::canonicalize(dir).ok()?;
    let probe = dir.join("probe");
    let _ = std::fs::remove_file(&probe);
    std::os::unix::fs::symlink("/nix/store/probe", &probe).ok()?;
    let ok = crate::projects::removable(&probe.to_string_lossy());
    let _ = std::fs::remove_file(&probe);
    if !ok {
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata("/").is_ok_and(|m| m.uid() != 0)
            },
            "removable refused {}, a folder of this test's own: it, or a folder above it, \
             can be changed by others (set TMPDIR to one only you can), or removable is wrong",
            dir.display()
        );
    }
    ok.then_some(dir)
}
