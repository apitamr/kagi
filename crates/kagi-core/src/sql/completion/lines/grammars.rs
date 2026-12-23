//! The line commands each engine's query tab takes: Kagi's own for the brokers and Redis's most used.

use super::LineGrammar;

/// A command: its name (one word, or two), a hint, its arguments in order and its options.
pub(super) struct Command {
    pub(super) name: &'static str,
    pub(super) hint: &'static str,
    pub(super) args: &'static [Arg],
    pub(super) options: &'static [Opt],
}

/// What an argument is.
pub(super) enum Arg {
    /// A table of this catalog namespace (a topic, a queue), as this noun.
    Names(&'static str, &'static str),
    /// One of these words.
    Words(&'static [&'static str]),
    /// Anything of the user's: a key, a payload.
    Free,
}

/// An option word.
pub(super) struct Opt {
    pub(super) word: &'static str,
    pub(super) hint: &'static str,
    pub(super) value: Value,
}

/// What follows an option word.
pub(super) enum Value {
    /// Nothing: a flag.
    None,
    /// A value of the user's.
    Free,
    /// One of these words.
    Words(&'static [&'static str]),
}

const fn cmd(
    name: &'static str,
    hint: &'static str,
    args: &'static [Arg],
    options: &'static [Opt],
) -> Command {
    Command {
        name,
        hint,
        args,
        options,
    }
}

const fn flag(word: &'static str, hint: &'static str) -> Opt {
    Opt {
        word,
        hint,
        value: Value::None,
    }
}

const fn takes(word: &'static str, hint: &'static str) -> Opt {
    Opt {
        word,
        hint,
        value: Value::Free,
    }
}

const fn one_of(word: &'static str, hint: &'static str, words: &'static [&'static str]) -> Opt {
    Opt {
        word,
        hint,
        value: Value::Words(words),
    }
}

/// The commands of `grammar`.
pub(super) fn commands(grammar: LineGrammar) -> &'static [Command] {
    match grammar {
        LineGrammar::Redis => REDIS,
        LineGrammar::Kafka => KAFKA,
        LineGrammar::Rabbitmq => RABBITMQ,
        LineGrammar::Mqtt => MQTT,
        LineGrammar::Nats => NATS,
    }
}

const TOPIC: Arg = Arg::Names("Topics", "topic");
const GROUP: Arg = Arg::Names("Consumer groups", "consumer group");
const QUEUE: Arg = Arg::Names("Queues", "queue");
const EXCHANGE: Arg = Arg::Names("Exchanges", "exchange");
const STREAM: Arg = Arg::Names("Streams", "stream");
const BUCKET: Arg = Arg::Names("Key-value", "bucket");
const QOS: Opt = one_of("QOS", "delivery guarantee", &["0", "1", "2"]);

const KAFKA: &[Command] = &[
    cmd("TOPICS", "the topics", &[], &[]),
    cmd("GROUPS", "the consumer groups", &[], &[]),
    cmd("BROKERS", "the brokers", &[], &[]),
    cmd("LAG", "group: how far behind", &[GROUP], &[]),
    cmd(
        "CONSUME",
        "topic [PARTITION p] [FROM …] [LIMIT n]",
        &[TOPIC],
        &[
            takes("PARTITION", "one partition"),
            takes("FROM", "-n back, an offset, or EARLIEST"),
            takes("LIMIT", "at most this many"),
        ],
    ),
    cmd(
        "PRODUCE",
        "topic [KEY key] [PARTITION p] payload",
        &[TOPIC, Arg::Free],
        &[
            takes("KEY", "the message's key"),
            takes("PARTITION", "to this partition"),
        ],
    ),
];

const RABBITMQ: &[Command] = &[
    cmd("OVERVIEW", "version, cluster and totals", &[], &[]),
    cmd("VHOSTS", "the virtual hosts", &[], &[]),
    cmd("QUEUES", "the queues", &[], &[]),
    cmd("EXCHANGES", "the exchanges", &[], &[]),
    cmd("BINDINGS", "[exchange]: the bindings", &[EXCHANGE], &[]),
    cmd(
        "PEEK",
        "queue [count]: taken and put back",
        &[QUEUE, Arg::Free],
        &[],
    ),
    cmd(
        "PUBLISH",
        "exchange routing-key payload",
        &[EXCHANGE, QUEUE, Arg::Free],
        &[],
    ),
    cmd("PURGE", "queue: drop its ready messages", &[QUEUE], &[]),
];

const MQTT: &[Command] = &[
    cmd(
        "PUBLISH",
        "topic payload [QOS n] [RETAIN]",
        &[Arg::Free, Arg::Free],
        &[QOS, flag("RETAIN", "kept for new subscribers")],
    ),
    cmd(
        "SUBSCRIBE",
        "filter… [QOS n]: + a level, # the rest",
        &[Arg::Free],
        &[QOS],
    ),
    cmd("UNSUBSCRIBE", "filter…", &[Arg::Free], &[]),
    cmd("SUBSCRIPTIONS", "this session's filters", &[], &[]),
    cmd(
        "SERIES",
        "filter [path]: numbers for the Chart",
        &[Arg::Free],
        &[],
    ),
    cmd("CLEAR", "forget what arrived", &[], &[]),
];

const NATS: &[Command] = &[
    cmd("PUB", "subject [payload]", &[Arg::Free], &[]),
    cmd("PUBLISH", "subject [payload]", &[Arg::Free], &[]),
    cmd(
        "REQ",
        "subject [payload]: shows the reply",
        &[Arg::Free],
        &[],
    ),
    cmd(
        "SUB",
        "subject [QUEUE group]: * a token, > the rest",
        &[Arg::Free],
        &[takes("QUEUE", "share messages with a group")],
    ),
    cmd("UNSUB", "subject", &[Arg::Free], &[]),
    cmd("SUBSCRIPTIONS", "this session's subjects", &[], &[]),
    cmd("CLEAR", "forget what arrived", &[], &[]),
    cmd("STREAMS", "JetStream's streams", &[], &[]),
    cmd(
        "STREAM",
        "name [subject] [LAST n]: its newest",
        &[STREAM],
        &[takes("LAST", "this many")],
    ),
    cmd("KV BUCKETS", "the key-value buckets", &[], &[]),
    cmd("KV KEYS", "bucket: its keys", &[BUCKET], &[]),
    cmd("KV GET", "bucket key", &[BUCKET, Arg::Free], &[]),
    cmd(
        "KV HISTORY",
        "bucket key: its revisions",
        &[BUCKET, Arg::Free],
        &[],
    ),
    cmd("KV PUT", "bucket key value", &[BUCKET, Arg::Free], &[]),
    cmd(
        "KV CREATE",
        "bucket key value: only if not there",
        &[BUCKET, Arg::Free],
        &[],
    ),
    cmd("KV DEL", "bucket key", &[BUCKET, Arg::Free], &[]),
    cmd(
        "KV PURGE",
        "bucket key: with its history",
        &[BUCKET, Arg::Free],
        &[],
    ),
    cmd("INFO", "the server's facts", &[], &[]),
];

const KEY: Arg = Arg::Free;

const REDIS: &[Command] = &[
    // Strings.
    cmd("GET", "key: a string's value", &[KEY], &[]),
    cmd(
        "SET",
        "key value [EX s|PX ms] [NX|XX] [KEEPTTL] [GET]",
        &[KEY, Arg::Free],
        &[
            takes("EX", "expire in seconds"),
            takes("PX", "expire in milliseconds"),
            takes("EXAT", "expire at a Unix time"),
            flag("NX", "only if it doesn't exist"),
            flag("XX", "only if it exists"),
            flag("KEEPTTL", "keep its time to live"),
            flag("GET", "return the old value"),
        ],
    ),
    cmd("MGET", "key…: several values", &[KEY], &[]),
    cmd("MSET", "key value …", &[KEY], &[]),
    cmd("SETNX", "key value: only if missing", &[KEY], &[]),
    cmd("SETEX", "key seconds value", &[KEY], &[]),
    cmd("GETDEL", "key: get and delete", &[KEY], &[]),
    cmd(
        "GETEX",
        "key [EX s|PERSIST]",
        &[KEY],
        &[
            takes("EX", "expire in seconds"),
            flag("PERSIST", "never expire"),
        ],
    ),
    cmd("APPEND", "key value", &[KEY], &[]),
    cmd("STRLEN", "key: a string's length", &[KEY], &[]),
    cmd("INCR", "key: add 1", &[KEY], &[]),
    cmd("INCRBY", "key n", &[KEY], &[]),
    cmd("INCRBYFLOAT", "key n", &[KEY], &[]),
    cmd("DECR", "key: subtract 1", &[KEY], &[]),
    cmd("DECRBY", "key n", &[KEY], &[]),
    cmd("GETRANGE", "key start end", &[KEY], &[]),
    // Keys.
    cmd("DEL", "key…: delete", &[KEY], &[]),
    cmd("UNLINK", "key…: delete in the background", &[KEY], &[]),
    cmd("EXISTS", "key…", &[KEY], &[]),
    cmd("TYPE", "key: its type", &[KEY], &[]),
    cmd("TTL", "key: seconds left", &[KEY], &[]),
    cmd("PTTL", "key: milliseconds left", &[KEY], &[]),
    cmd(
        "EXPIRE",
        "key seconds [NX|XX|GT|LT]",
        &[KEY, Arg::Free],
        &[
            flag("NX", "only without one"),
            flag("XX", "only with one"),
            flag("GT", "only if longer"),
            flag("LT", "only if shorter"),
        ],
    ),
    cmd("PEXPIRE", "key milliseconds", &[KEY], &[]),
    cmd("EXPIREAT", "key unix-time", &[KEY], &[]),
    cmd("PERSIST", "key: never expire", &[KEY], &[]),
    cmd("RENAME", "key newkey", &[KEY], &[]),
    cmd("RENAMENX", "key newkey: only if free", &[KEY], &[]),
    cmd(
        "COPY",
        "source destination [REPLACE]",
        &[KEY, KEY],
        &[flag("REPLACE", "over one there")],
    ),
    cmd(
        "SCAN",
        "cursor [MATCH pattern] [COUNT n] [TYPE t]",
        &[Arg::Free],
        &[
            takes("MATCH", "a glob pattern"),
            takes("COUNT", "about this many a call"),
            one_of(
                "TYPE",
                "only of this type",
                &["string", "list", "set", "zset", "hash", "stream"],
            ),
        ],
    ),
    cmd("KEYS", "pattern: every match (slow)", &[Arg::Free], &[]),
    cmd("RANDOMKEY", "a random key", &[], &[]),
    cmd("DUMP", "key: serialized", &[KEY], &[]),
    cmd("OBJECT ENCODING", "key", &[KEY], &[]),
    cmd("OBJECT IDLETIME", "key", &[KEY], &[]),
    cmd("OBJECT FREQ", "key", &[KEY], &[]),
    cmd("MEMORY USAGE", "key: its bytes", &[KEY], &[]),
    // Hashes.
    cmd("HGET", "key field", &[KEY], &[]),
    cmd("HGETALL", "key: every field", &[KEY], &[]),
    cmd("HSET", "key field value …", &[KEY], &[]),
    cmd("HSETNX", "key field value", &[KEY], &[]),
    cmd("HMGET", "key field…", &[KEY], &[]),
    cmd("HDEL", "key field…", &[KEY], &[]),
    cmd("HEXISTS", "key field", &[KEY], &[]),
    cmd("HKEYS", "key: its fields", &[KEY], &[]),
    cmd("HVALS", "key: its values", &[KEY], &[]),
    cmd("HLEN", "key: how many fields", &[KEY], &[]),
    cmd("HINCRBY", "key field n", &[KEY], &[]),
    cmd(
        "HSCAN",
        "key cursor [MATCH p] [COUNT n]",
        &[KEY, Arg::Free],
        &[
            takes("MATCH", "a glob pattern"),
            takes("COUNT", "about this many"),
        ],
    ),
    // Lists.
    cmd("LPUSH", "key value…: to the front", &[KEY], &[]),
    cmd("RPUSH", "key value…: to the back", &[KEY], &[]),
    cmd("LPOP", "key [count]", &[KEY], &[]),
    cmd("RPOP", "key [count]", &[KEY], &[]),
    cmd("LRANGE", "key start stop: 0 -1 for all", &[KEY], &[]),
    cmd("LLEN", "key: its length", &[KEY], &[]),
    cmd("LINDEX", "key index", &[KEY], &[]),
    cmd("LSET", "key index value", &[KEY], &[]),
    cmd("LREM", "key count value", &[KEY], &[]),
    cmd("LTRIM", "key start stop", &[KEY], &[]),
    cmd(
        "LMOVE",
        "source destination LEFT|RIGHT LEFT|RIGHT",
        &[
            KEY,
            KEY,
            Arg::Words(&["LEFT", "RIGHT"]),
            Arg::Words(&["LEFT", "RIGHT"]),
        ],
        &[],
    ),
    // Sets.
    cmd("SADD", "key member…", &[KEY], &[]),
    cmd("SREM", "key member…", &[KEY], &[]),
    cmd("SMEMBERS", "key: every member", &[KEY], &[]),
    cmd("SISMEMBER", "key member", &[KEY], &[]),
    cmd("SCARD", "key: how many", &[KEY], &[]),
    cmd("SINTER", "key…: in all", &[KEY], &[]),
    cmd("SUNION", "key…: in any", &[KEY], &[]),
    cmd("SDIFF", "key…: in the first only", &[KEY], &[]),
    cmd("SRANDMEMBER", "key [count]", &[KEY], &[]),
    cmd("SPOP", "key [count]", &[KEY], &[]),
    cmd(
        "SSCAN",
        "key cursor [MATCH p]",
        &[KEY, Arg::Free],
        &[
            takes("MATCH", "a glob pattern"),
            takes("COUNT", "about this many"),
        ],
    ),
    // Sorted sets.
    cmd(
        "ZADD",
        "key [NX|XX] [GT|LT] [CH] score member…",
        &[KEY],
        &[
            flag("NX", "only new members"),
            flag("XX", "only existing"),
            flag("GT", "only to raise"),
            flag("LT", "only to lower"),
            flag("CH", "count changed ones"),
        ],
    ),
    cmd(
        "ZRANGE",
        "key start stop [BYSCORE|BYLEX] [REV] [WITHSCORES]",
        &[KEY, Arg::Free, Arg::Free],
        &[
            flag("BYSCORE", "by score"),
            flag("BYLEX", "by name"),
            flag("REV", "highest first"),
            takes("LIMIT", "offset count"),
            flag("WITHSCORES", "with scores"),
        ],
    ),
    cmd(
        "ZREVRANGE",
        "key start stop [WITHSCORES]",
        &[KEY, Arg::Free, Arg::Free],
        &[flag("WITHSCORES", "with scores")],
    ),
    cmd(
        "ZRANGEBYSCORE",
        "key min max [WITHSCORES]",
        &[KEY, Arg::Free, Arg::Free],
        &[
            flag("WITHSCORES", "with scores"),
            takes("LIMIT", "offset count"),
        ],
    ),
    cmd("ZSCORE", "key member", &[KEY], &[]),
    cmd("ZRANK", "key member", &[KEY], &[]),
    cmd("ZCARD", "key: how many", &[KEY], &[]),
    cmd("ZCOUNT", "key min max", &[KEY], &[]),
    cmd("ZINCRBY", "key n member", &[KEY], &[]),
    cmd("ZREM", "key member…", &[KEY], &[]),
    cmd("ZPOPMIN", "key [count]", &[KEY], &[]),
    cmd("ZPOPMAX", "key [count]", &[KEY], &[]),
    cmd(
        "ZSCAN",
        "key cursor [MATCH p]",
        &[KEY, Arg::Free],
        &[
            takes("MATCH", "a glob pattern"),
            takes("COUNT", "about this many"),
        ],
    ),
    // Streams.
    cmd(
        "XADD",
        "key [MAXLEN n] *|id field value …",
        &[KEY],
        &[
            takes("MAXLEN", "keep at most"),
            flag("NOMKSTREAM", "only if it exists"),
        ],
    ),
    cmd(
        "XRANGE",
        "key start end [COUNT n]: - + for all",
        &[KEY, Arg::Free, Arg::Free],
        &[takes("COUNT", "at most")],
    ),
    cmd(
        "XREVRANGE",
        "key end start [COUNT n]",
        &[KEY, Arg::Free, Arg::Free],
        &[takes("COUNT", "at most")],
    ),
    cmd("XLEN", "key: how many entries", &[KEY], &[]),
    cmd("XDEL", "key id…", &[KEY], &[]),
    cmd(
        "XTRIM",
        "key MAXLEN n",
        &[KEY],
        &[
            takes("MAXLEN", "keep at most"),
            takes("MINID", "drop older"),
        ],
    ),
    cmd("XINFO STREAM", "key", &[KEY], &[]),
    cmd("XINFO GROUPS", "key", &[KEY], &[]),
    cmd(
        "XREAD",
        "[COUNT n] STREAMS key… id…",
        &[],
        &[
            takes("COUNT", "at most"),
            takes("BLOCK", "wait milliseconds"),
            flag("STREAMS", "the keys, then ids"),
        ],
    ),
    // Pub/sub.
    cmd("PUBLISH", "channel message", &[Arg::Free], &[]),
    cmd(
        "PUBSUB CHANNELS",
        "[pattern]: channels with subscribers",
        &[],
        &[],
    ),
    // The server.
    cmd("PING", "check the connection", &[], &[]),
    cmd(
        "INFO",
        "[section]: the server's facts",
        &[Arg::Words(&[
            "server",
            "clients",
            "memory",
            "persistence",
            "stats",
            "replication",
            "cpu",
            "keyspace",
        ])],
        &[],
    ),
    cmd("DBSIZE", "how many keys", &[], &[]),
    cmd("SELECT", "index: another database", &[Arg::Free], &[]),
    cmd(
        "FLUSHDB",
        "delete this database's keys",
        &[],
        &[flag("ASYNC", "in the background")],
    ),
    cmd("CONFIG GET", "parameter", &[Arg::Free], &[]),
    cmd("CONFIG SET", "parameter value", &[Arg::Free], &[]),
    cmd("CLIENT LIST", "the connections", &[], &[]),
    cmd("SLOWLOG GET", "[count]: slow commands", &[], &[]),
    cmd("TIME", "the server's clock", &[], &[]),
    cmd("LASTSAVE", "the last save", &[], &[]),
];
