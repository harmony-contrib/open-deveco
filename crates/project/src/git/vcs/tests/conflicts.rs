use super::*;
use open_deveco_core::plugin::vcs::MergeResult;

fn conflict(path: &str, files: [&[u8]; 3]) -> Repo {
    let repo = Repo::new("conflict");
    let write = |data: &[u8], msg: &str| {
        std::fs::write(repo.0.join(path), data).unwrap();
        repo.git(&["add", "--", path]);
        repo.git(&["commit", "-m", msg]);
    };
    write(files[0], "base");
    repo.git(&["branch", "incoming"]);
    write(files[1], "left");
    repo.git(&["checkout", "incoming"]);
    write(files[2], "right");
    repo.git(&["checkout", "main"]);
    repo.apply(Operation::Merge {
        name: "incoming".into(),
    });
    repo
}

#[test]
fn binary_stage_choice_checks_worktree_and_does_not_serialize() {
    let path = "file with spaces.bin";
    let files: [&[u8]; 3] = [b"base\0", b"\xff\0red", b"\x81\0green"];
    for (side, expected) in [
        (MergeResult::Yours, files[1]),
        (MergeResult::Theirs, files[2]),
    ] {
        let repo = conflict(path, files);
        let Response::Status { changes, .. } = repo.read(Operation::Status) else {
            panic!()
        };
        assert_eq!(changes[0].message, "UU");
        let Response::MergeEditor(original) =
            repo.read(Operation::MergeEditor { path: path.into() })
        else {
            panic!()
        };
        let binary = original.binary.as_ref().unwrap();
        assert_eq!(binary.ours.as_ref().unwrap().bytes, 5);
        assert!(binary.theirs.as_ref().unwrap().timestamp.is_some());
        assert!(binary.theirs.as_ref().unwrap().image.is_none());
        assert!(original.working.is_none());
        let save = |result| Operation::SaveResolution {
            path: path.into(),
            original: original.clone(),
            result,
        };
        assert!(
            execute(
                &repo.0,
                &request(save(MergeResult::Text("not bytes".into())))
            )
            .is_err()
        );
        let action = save(side);
        assert!(serde_json::to_string(&action).is_err());
        let Response::Preview(preview) = repo.read(action.clone()) else {
            panic!()
        };
        let file = repo.0.join(path);
        let prev = std::fs::read(&file).unwrap();
        std::fs::write(&file, b"changed after review").unwrap();
        let mut stale = request(action.clone());
        stale.confirmation = Some(preview);
        assert!(execute(&repo.0, &stale).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"changed after review");
        std::fs::write(&file, prev).unwrap();
        repo.apply(action);
        assert_eq!(std::fs::read(&file).unwrap(), expected);
        assert!(
            Repository(&repo.0)
                .git(&["ls-files", "--unmerged", "--", path])
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn image_merge_keeps_all_three_previews_and_stages_the_original_blob() {
    let png = |rgb: [u8; 3]| {
        let img = image::RgbImage::from_pixel(12, 16, image::Rgb(rgb));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let images = [png([0, 0, 255]), png([255, 0, 0]), png([0, 255, 0])];
    let repo = conflict("a.png", images.each_ref().map(Vec::as_slice));
    let Response::MergeEditor(original) = repo.read(Operation::MergeEditor {
        path: "a.png".into(),
    }) else {
        panic!()
    };
    let binary = original.binary.as_ref().unwrap();
    for (side, channel) in [(&binary.base, 2), (&binary.ours, 0), (&binary.theirs, 1)] {
        let image = side.as_ref().unwrap().image.as_ref().unwrap();
        assert_eq!((image.width, image.height, image.bits), (12, 16, 24));
        assert_eq!(image.rgba[channel], 255);
    }
    repo.apply(Operation::SaveResolution {
        path: "a.png".into(),
        original,
        result: MergeResult::Theirs,
    });
    assert_eq!(std::fs::read(repo.0.join("a.png")).unwrap(), images[2]);
}

#[test]
fn text_merge_recovers_the_ancestor_before_proposing_a_nonoverlapping_result() {
    let repo = conflict(
        "code.js",
        [
            b"const a = f(1,2);\n",
            b"const a = f(3,2);\n",
            b"const a = f(1,4);\n",
        ],
    );
    let Response::MergeEditor(original) = repo.read(Operation::MergeEditor {
        path: "code.js".into(),
    }) else {
        panic!()
    };
    assert!(original.binary.is_none());
    assert_eq!(
        original.regions[0].edits.simple.as_deref(),
        Some("const a = f(3,4);\n")
    );
}
