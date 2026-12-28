# Assistant

Ask an AI service about your database, or for a query. It writes; you run.

The assistant is off until you set it up, and Kagi has no AI service of its own: you bring a key, or a model on your computer.

## Set it up

In **Settings › Assistant**:

1. Pick a **Service**: OpenAI, OpenRouter, or Ollama on your computer. For any other with OpenAI's chat completions, pick Other and give its **Address**, as in `https://api.example.com/v1`.
2. Pick a **Model**. Opening the list asks the service for the ones it has; type to search it. A name that isn't listed can be typed too.
3. Paste your **API key** and press `Enter`. Ollama needs none.

**Give a local model room.** Ollama reads 4,096 tokens unless told otherwise, and drops the rest of a longer question without a word, so it wouldn't know a big schema. Start it with `OLLAMA_CONTEXT_LENGTH=32768`.

The key is in [your system's keychain](passwords.md), kept for that service only: change to another and Kagi asks for its own. Settings shows only how a saved key starts, as in `ky123*****`, until you press its eye.

## Ask

Press `Cmd+Shift+A`, or `Ctrl+Shift+A` on Windows and Linux, for the chat beside your tabs. `Enter` sends, and `Shift+Enter` starts a new line.

It knows the schema and the query tab in front, or what you selected there. So "why does this fail?" is enough after an error.

**Open in a query tab** puts a query of the answer in a tab. Kagi never runs one by itself. Read it first: a model can be wrong, and [safe mode](first-connection.md) and the warnings work as for your own queries.

Answers can be selected and copied. **Stop** ends one at once.

It keeps to databases: asked for anything else, it is told to decline. That is up to the model, and a very small one may answer all the same.

**ctx** beside Send is how much of what the model reads at once the chat takes, as the service counts it. Point at it for the tokens. Not every service says how much its models read; then only the tokens show, or nothing. When a question with its schema and chat is more than fits, Kagi asks with less of them, and a line under the answer says so.

**New chat** (the plus) starts afresh: a new chat sends nothing of the others, which keeps it to the point and its context small. The clock lists the connection's earlier chats, to go on with one. **Delete this chat** (the bin) erases the one shown, from the disk too.

Chats belong to their connection, and the last one is there again when you come back to it.

## What is sent

With each question, to the address you set and nowhere else:

- The kind of database, and the names of its tables and columns with their types. A schema too big to send whole is sent in part, the tables you name first: about 120 KB of it to a service, 32 KB to a model of your own.
- The query in front. If a run failed, that statement and the first line of its error, with `…` for the values Kagi finds in it, as in `Duplicate entry '…'`.
- The chat with that same service, its newest questions and answers if it is a long one. What you asked another one stays out.

Opening the list of models in Settings asks that address for it, and so does the first answer, to learn how much the model reads. That sends your key and nothing else.

Never the rows of a table or a result, nor the connection's name, address, user or password. What you type yourself goes as you typed it, so a value in your own query, as in `WHERE email = 'ana@example.com'`, goes along. And a database that writes a value as a plain word in the middle of its message can get it past Kagi.

What the service does with it is up to the service. With a model on your computer, nothing leaves it.
