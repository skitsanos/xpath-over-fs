use std::fs;
use std::io::ErrorKind;
#[cfg(unix)]
use xpath_over_fs::{CompiledQuery, QueryValue};
use xpath_over_fs::{NativeTree, NodeKind};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn rejects_missing_file_and_empty_roots() -> TestResult {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("entry");
    let missing = NativeTree::open(&path).err().unwrap();
    assert_eq!(missing.operation(), "validate root");
    assert_eq!(missing.path(), path);
    assert_eq!(missing.io_error().kind(), ErrorKind::NotFound);

    fs::write(&path, [])?;
    let file = NativeTree::open(&path).err().unwrap();
    assert_eq!(file.path(), path);
    assert_eq!(file.io_error().kind(), ErrorKind::NotADirectory);
    assert!(NativeTree::open("").is_err());
    Ok(())
}

#[test]
fn an_empty_listing_is_cached() -> TestResult {
    let temp = tempfile::tempdir()?;
    let tree = NativeTree::open(temp.path())?;
    assert_eq!(tree.root().children()?.len(), 0);
    fs::write(temp.path().join("late"), [])?;
    assert_eq!(
        tree.root().preorder().collect::<Result<Vec<_>, _>>()?,
        [tree.root()]
    );
    assert_eq!(NativeTree::open(temp.path())?.root().children()?.len(), 1);
    Ok(())
}

#[test]
fn includes_hidden_and_ignored_entries() -> TestResult {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("ignored.log"), [])?;
    fs::write(temp.path().join(".gitignore"), "ignored.log\n")?;
    fs::write(temp.path().join(".env"), [])?;
    let tree = NativeTree::open(temp.path())?;
    let paths = tree
        .root()
        .children()?
        .map(|n| n.path().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [".env", ".gitignore", "ignored.log"].map(|p| temp.path().join(p))
    );
    Ok(())
}

#[test]
fn hard_links_have_separate_identities() -> TestResult {
    let temp = tempfile::tempdir()?;
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    fs::write(&a, b"hello")?;
    fs::hard_link(&a, &b)?;
    let tree = NativeTree::open(temp.path())?;
    let entries: Vec<_> = tree.root().children()?.collect();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|n| n.kind() == NodeKind::File));
    assert_ne!(entries[0], entries[1]);
    assert_eq!(entries[0].path(), Some(a));
    assert_eq!(entries[1].path(), Some(b));
    Ok(())
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    #[test]
    fn follows_a_root_link_and_keeps_its_spelling() -> TestResult {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("target");
        fs::create_dir_all(target.join("sub"))?;
        fs::write(target.join("sub/file"), "hello")?;
        // Distinguish the target's own timestamp from the link's.
        let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000);
        fs::File::open(&target)?.set_modified(past)?;
        let link = temp.path().join("link");
        symlink("target", &link)?;
        let chain = temp.path().join("chain");
        symlink("link", &chain)?;
        for (path, spelled) in [
            (link.clone(), &link),
            (link.join(""), &link),
            (link.join("."), &link),
            (chain.clone(), &chain),
        ] {
            let tree = NativeTree::open(path)?;
            let root = tree.root();
            assert_eq!(root.kind(), NodeKind::Directory);
            assert_eq!(root.path().as_ref(), Some(spelled));
            assert_eq!(root.attribute("modified")?.unwrap().value(), "1000");
            let last = root.preorder().last().unwrap()?;
            assert_eq!(last.path(), Some(spelled.join("sub/file")));
            assert_eq!(last.attribute("path")?.unwrap().value(), "sub/file");
        }
        Ok(())
    }

    #[test]
    fn root_links_must_lead_to_a_directory() -> TestResult {
        let temp = tempfile::tempdir()?;
        fs::write(temp.path().join("file"), [])?;
        for (target, kind) in [
            ("absent", ErrorKind::NotFound),
            ("file", ErrorKind::NotADirectory),
        ] {
            let link = temp.path().join(format!("to-{target}"));
            symlink(target, &link)?;
            let error = NativeTree::open(&link).err().unwrap();
            assert_eq!(error.operation(), "validate root");
            assert_eq!(error.path(), link);
            assert_eq!(error.io_error().kind(), kind);
        }
        Ok(())
    }

    #[test]
    fn a_link_inside_a_linked_root_stays_a_leaf() -> TestResult {
        let temp = tempfile::tempdir()?;
        let target = temp.path().join("target");
        fs::create_dir(&target)?;
        symlink("..", target.join("back"))?;
        let link = temp.path().join("link");
        symlink("target", &link)?;
        // Every evaluation path must agree, streamed, relational and generic.
        for (source, expected) in [
            ("count(//file)", 0.0),
            ("count(//file/preceding-sibling::file)", 0.0),
            ("count(//symlink)", 1.0),
            ("count(//node())", 2.0),
        ] {
            let query = CompiledQuery::compile(source)?;
            assert_eq!(
                query.evaluate(&link)?,
                QueryValue::Number(expected),
                "{source}"
            );
        }
        Ok(())
    }

    #[test]
    fn cycles_and_dangling_links_are_leaves() -> TestResult {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("d");
        fs::create_dir(&dir)?;
        fs::write(dir.join("f"), [])?;
        symlink("..", dir.join("back"))?;
        symlink("absent", temp.path().join("missing"))?;
        let tree = NativeTree::open(temp.path())?;
        let nodes = tree
            .root()
            .preorder()
            .take(6)
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(nodes.len(), 5);
        assert_eq!(nodes[3].kind(), NodeKind::File);
        for (i, path) in [(2, "d/back"), (4, "missing")] {
            assert_eq!(nodes[i].kind(), NodeKind::Symlink);
            assert_eq!(nodes[i].path(), Some(temp.path().join(path)));
            assert_eq!(nodes[i].children()?.len(), 0);
        }
        Ok(())
    }

    #[test]
    fn refuses_a_cached_directory_replaced_by_a_link() -> TestResult {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("child");
        fs::create_dir(&path)?;
        let tree = NativeTree::open(temp.path())?;
        let child = tree.root().children()?.next().unwrap();
        fs::remove_dir(&path)?;
        symlink(temp.path(), &path)?;
        let error = child.children().err().unwrap();
        assert_eq!(error.path(), path);
        assert_eq!(error.operation(), "read directory");
        Ok(())
    }

    // The macOS fixture volume rejects these bytes at creation (EILSEQ).
    // The native sorting unit test also runs on macOS, without disk I/O.
    #[cfg(not(target_vendor = "apple"))]
    #[test]
    fn orders_non_unicode_names_without_lossy_conversion() -> TestResult {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let temp = tempfile::tempdir()?;
        let names = [0xfe, 0xff].map(|b| temp.path().join(OsStr::from_bytes(&[b])));
        for path in names.iter().rev() {
            fs::write(path, [])?;
        }
        let tree = NativeTree::open(temp.path())?;
        let paths = tree
            .root()
            .children()?
            .map(|n| n.path().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(paths, names);
        Ok(())
    }

    #[test]
    fn sockets_are_opaque_leaves() -> TestResult {
        let temp = tempfile::tempdir()?;
        let _socket = UnixListener::bind(temp.path().join("sock"))?;
        let tree = NativeTree::open(temp.path())?;
        let socket = tree.root().children()?.next().unwrap();
        assert_eq!(socket.kind(), NodeKind::Other);
        assert_eq!(socket.children()?.len(), 0);
        Ok(())
    }
}
