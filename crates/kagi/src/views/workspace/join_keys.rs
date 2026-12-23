/*!
 * The joins autocomplete offers after `JOIN`: a `JoinGraph` of declared and guessed keys,
 * built off the UI thread once per schema read and shared by the query tabs.
 */

use gpui::{Context, Entity, Subscription, Task};
use kagi_core::{Catalog, JoinGraph};

use crate::state::session::LiveSession;

/// The joins along the schema's foreign keys.
pub struct JoinKeys {
    graph: JoinGraph,
    /// `None` until a read starts. Dropping it gives up a read of an older schema.
    reading: Option<Task<()>>,
    /// A failed read is tried again once, not on every keystroke.
    retried: bool,
    _schema: Subscription,
}

impl JoinKeys {
    /// Joins for the schema in `catalog`, read again whenever it changes.
    pub fn new(catalog: &Entity<Catalog>, cx: &mut Context<Self>) -> Self {
        Self {
            graph: JoinGraph::default(),
            reading: None,
            retried: false,
            _schema: cx.observe(catalog, |this, _, _| {
                this.graph = JoinGraph::default();
                this.reading = None;
                this.retried = false;
            }),
        }
    }

    /// The joins, once read; none before.
    pub fn graph(&self) -> &JoinGraph {
        &self.graph
    }

    /// Whether the keys still have to be read.
    pub fn unread(&self) -> bool {
        self.reading.is_none()
    }

    /**
     * Starts reading the keys of `catalog`'s tables, unless it has. A namespace whose read
     * fails keeps only the guessed keys, and the read may start once more.
     */
    pub fn read(
        &mut self,
        session: &LiveSession,
        catalog: &Entity<Catalog>,
        cx: &mut Context<Self>,
    ) {
        if !self.unread() {
            return;
        }
        let catalog = catalog.read(cx).clone();
        let namespaces: Vec<(String, Vec<String>)> = catalog
            .namespaces
            .iter()
            .map(|ns| {
                let tables: Vec<String> = ns.base_tables().map(|t| t.name.clone()).collect();
                (ns.name.clone(), tables)
            })
            .filter(|(_, tables)| !tables.is_empty())
            .collect();
        let session = session.clone();
        self.reading =
            Some(cx.spawn(async move |this, cx| {
                let mut keys = Vec::new();
                let mut failed = false;
                for (namespace, tables) in namespaces {
                    let at_once = cx.update(|cx| session.foreign_keys(namespace.clone(), cx));
                    match at_once.await {
                        Ok(Some(found)) => keys.extend(found),
                        Ok(None) => {
                            let read = cx.update(|cx| {
                                session.structures(Some(namespace.clone()), tables.clone(), cx)
                            });
                            let found = tables.into_iter().zip(read.await).flat_map(
                                |(table, structure)| {
                                    let declared = structure.map(|s| s.foreign_keys);
                                    declared
                                        .unwrap_or_default()
                                        .into_iter()
                                        .map(move |key| (table.clone(), key))
                                },
                            );
                            keys.extend(kagi_core::SchemaKey::in_namespace(&namespace, found));
                        }
                        Err(_) => failed = true,
                    }
                }
                // Guessing keys looks through every table: off the UI thread.
                let graph = cx
                    .background_executor()
                    .spawn(async move { JoinGraph::new(&catalog, &keys) })
                    .await;
                this.update(cx, |this, cx| {
                    this.graph = graph;
                    if failed && !this.retried {
                        this.retried = true;
                        this.reading = None;
                    }
                    cx.notify();
                })
                .ok();
            }));
    }
}
