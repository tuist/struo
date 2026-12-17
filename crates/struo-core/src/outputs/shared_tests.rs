use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use super::share_read_only_outputs;
use crate::WorkspacePath;

fn bytes(seed: u8) -> Vec<u8> {
    (0..256 * 1024_u32)
        .map(|index| seed ^ index.to_le_bytes()[0] ^ index.to_le_bytes()[1])
        .collect()
}

fn inode(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().ino()
}

fn outputs(paths: &[&str]) -> Vec<WorkspacePath> {
    paths
        .iter()
        .map(|path| WorkspacePath::try_from(*path).unwrap())
        .collect()
}

#[tokio::test]
async fn identical_files_of_read_only_outputs_share_one_copy() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    for layout in ["one", "two"] {
        let blobs = root.join(layout).join("blobs");
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::write(blobs.join("base"), bytes(1)).unwrap();
        std::fs::write(blobs.join("small"), b"index").unwrap();
    }
    std::fs::write(root.join("two/blobs/layer"), bytes(2)).unwrap();
    std::fs::write(root.join("two/blobs/script"), bytes(1)).unwrap();
    std::fs::set_permissions(
        root.join("two/blobs/script"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let saved = share_read_only_outputs(root, outputs(&["one", "two"]))
        .await
        .unwrap();

    assert_eq!(saved, 256 * 1024);
    assert_eq!(
        inode(&root.join("one/blobs/base")),
        inode(&root.join("two/blobs/base"))
    );
    assert_ne!(
        inode(&root.join("one/blobs/small")),
        inode(&root.join("two/blobs/small"))
    );
    assert_ne!(
        inode(&root.join("one/blobs/base")),
        inode(&root.join("two/blobs/script"))
    );
    assert_eq!(
        std::fs::read(root.join("two/blobs/base")).unwrap(),
        bytes(1)
    );
    assert_eq!(
        std::fs::read(root.join("two/blobs/layer")).unwrap(),
        bytes(2)
    );
    assert_eq!(
        std::fs::metadata(root.join("two/blobs/script"))
            .unwrap()
            .mode()
            & 0o777,
        0o755
    );
}

#[tokio::test]
async fn a_changed_copy_is_not_linked_and_unused_copies_are_removed() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    std::fs::create_dir_all(root.join("one")).unwrap();
    std::fs::write(root.join("one/base"), bytes(1)).unwrap();
    share_read_only_outputs(root, outputs(&["one"]))
        .await
        .unwrap();

    // Something broke the promise and wrote into the shared copy in place.
    std::fs::OpenOptions::new()
        .write(true)
        .open(root.join("one/base"))
        .and_then(|mut file| std::io::Write::write_all(&mut file, b"damaged"))
        .unwrap();
    std::fs::create_dir_all(root.join("two")).unwrap();
    std::fs::write(root.join("two/base"), bytes(1)).unwrap();
    let saved = share_read_only_outputs(root, outputs(&["two"]))
        .await
        .unwrap();

    assert_eq!(saved, 0);
    assert_eq!(std::fs::read(root.join("two/base")).unwrap(), bytes(1));
    assert_ne!(inode(&root.join("one/base")), inode(&root.join("two/base")));

    std::fs::remove_dir_all(root.join("one")).unwrap();
    std::fs::remove_dir_all(root.join("two")).unwrap();
    share_read_only_outputs(root, Vec::new()).await.unwrap();
    let left = walk(&root.join(".struo/shared"));
    assert_eq!(left, 0, "unused shared copies remain");
}

fn walk(path: &Path) -> usize {
    std::fs::read_dir(path).map_or(0, |entries| {
        entries
            .map(|entry| {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path())
                } else {
                    1
                }
            })
            .sum()
    })
}
