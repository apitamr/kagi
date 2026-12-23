/*!
 * A session's files as the tabs get them: writes refused while the connection is read-only,
 * checked as each starts (the safe mode may change while a dialog is open).
 */

use std::sync::{Arc, Mutex, atomic::AtomicBool};

use kagi_core::{Download, Engine, Error, Files, Result, SafeMode, Transfer, Upload};

use super::{READ_ONLY, lock_quiet};

/// `inner`, refusing writes while `safety` says read-only.
pub(super) struct GuardedFiles {
    pub(super) inner: Arc<dyn Files>,
    pub(super) safety: Arc<Mutex<(Engine, SafeMode)>>,
}

impl GuardedFiles {
    fn refusal(&self) -> Result<()> {
        if lock_quiet(&self.safety).1 == SafeMode::ReadOnly {
            Err(Error::Query(READ_ONLY.into()))
        } else {
            Ok(())
        }
    }
}

impl Files for GuardedFiles {
    fn store(&self, namespace: &str, table: &str) -> Option<String> {
        self.inner.store(namespace, table)
    }

    fn makes_folders(&self) -> bool {
        self.inner.makes_folders()
    }

    fn download(
        &self,
        namespace: &str,
        items: &[Download],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
        go_on: &dyn Fn(Transfer) -> bool,
    ) -> Result<Transfer> {
        self.inner
            .download(namespace, items, progress, cancel, go_on)
    }

    fn upload(
        &self,
        namespace: &str,
        items: &[Upload],
        progress: &mut dyn FnMut(Transfer),
        cancel: &AtomicBool,
    ) -> Result<Transfer> {
        self.refusal()?;
        self.inner.upload(namespace, items, progress, cancel)
    }

    fn make_folder(&self, namespace: &str, key: &str) -> Result<()> {
        self.refusal()?;
        self.inner.make_folder(namespace, key)
    }

    fn existing(&self, namespace: &str, keys: &[String]) -> Result<Vec<String>> {
        self.inner.existing(namespace, keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Takes;

    impl Files for Takes {
        fn download(
            &self,
            _: &str,
            _: &[Download],
            _: &mut dyn FnMut(Transfer),
            _: &AtomicBool,
            _: &dyn Fn(Transfer) -> bool,
        ) -> Result<Transfer> {
            Ok(Transfer::default())
        }

        fn upload(
            &self,
            _: &str,
            _: &[Upload],
            _: &mut dyn FnMut(Transfer),
            _: &AtomicBool,
        ) -> Result<Transfer> {
            Ok(Transfer::default())
        }

        fn make_folder(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }

        fn existing(&self, _: &str, _: &[String]) -> Result<Vec<String>> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_read_only_connection_refuses_writes_and_reads_on() {
        let safety = Arc::new(Mutex::new((Engine::S3, SafeMode::ReadOnly)));
        let files = GuardedFiles {
            inner: Arc::new(Takes),
            safety: safety.clone(),
        };
        let cancel = AtomicBool::new(false);
        assert!(files.upload("b", &[], &mut |_| {}, &cancel).is_err());
        assert!(files.make_folder("b", "a/").is_err());
        assert!(
            files
                .download("b", &[], &mut |_| {}, &cancel, &|_| true)
                .is_ok()
        );
        assert!(files.existing("b", &[]).is_ok());

        lock_quiet(&safety).1 = SafeMode::Ask;
        assert!(files.upload("b", &[], &mut |_| {}, &cancel).is_ok());
        assert!(files.make_folder("b", "a/").is_ok());
    }
}
