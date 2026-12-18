# HTTP API

`lumora-vault-server` listens on `http://127.0.0.1:4319` by default. Request
bodies are JSON (`Content-Type: application/json`). Identifiers are UUIDs and
timestamps are RFC 3339 strings in UTC.

## Errors

Failed requests return a status code and a body:

```json
{ "code": "not_found", "message": "collection 0193… was not found" }
```

| Code | Status | Meaning |
| --- | --- | --- |
| `invalid_input` | 400 | The request cannot be accepted (empty question, bad setting, missing folder). |
| `forbidden_host` | 403 | The `Host` header is not this computer. |
| `not_found` | 404 | The collection, document, conversation, workflow or run does not exist. |
| `document_error` | 422 | A file could not be read. |
| `model_error` | 502 | Ollama refused the request, e.g. the model is not installed. |
| `runtime_unavailable` | 503 | Ollama is not running at the configured address. |
| `database_error`, `vector_store_error`, `io_error`, `json_error` | 500 | Storage failed. |

## Endpoints

### Service

| Method | Path | Returns |
| --- | --- | --- |
| `GET` | `/health` | `{ "status": "ok", "version": "0.1.0" }` |
| `GET` | `/api/runtime` | Whether Ollama is reachable and its installed models. |
| `GET` | `/api/settings` | `{ "chat_model", "embedding_model", "top_k", "temperature" }` |
| `PUT` | `/api/settings` | Saves and returns the settings. `top_k` is 1–20, `temperature` 0–2. |

### Collections and documents

| Method | Path | Body | Returns |
| --- | --- | --- | --- |
| `GET` | `/api/collections` | | Collections with `document_count` and `chunk_count`. |
| `POST` | `/api/collections` | `{ "name" }` | `201` and the collection. |
| `GET` | `/api/collections/{id}` | | The collection. |
| `PATCH` | `/api/collections/{id}` | `{ "name" }` | The renamed collection. |
| `DELETE` | `/api/collections/{id}` | | `204`; removes documents and vectors. |
| `GET` | `/api/collections/{id}/documents` | | Documents, by path. |
| `DELETE` | `/api/collections/{id}/documents/{document_id}` | | `204`. |
| `POST` | `/api/collections/{id}/ingest` | `{ "path" }` | `{ "added", "updated", "unchanged", "removed", "chunks", "failed": [{ "path", "reason" }] }` |

### Questions and conversations

| Method | Path | Body | Returns |
| --- | --- | --- | --- |
| `POST` | `/api/ask` | `{ "question", "collection_id"?, "conversation_id"? }` | An event stream (below). |
| `GET` | `/api/conversations` | | Conversations, most recent first. |
| `GET` | `/api/conversations/{id}` | | The conversation. |
| `DELETE` | `/api/conversations/{id}` | | `204`. |
| `GET` | `/api/conversations/{id}/messages` | | Messages with their `citations`. |

Without `collection_id` (and without a conversation that has one) the model
answers without documents.

### Workflows

| Method | Path | Body | Returns |
| --- | --- | --- | --- |
| `GET` | `/api/workflows` | | Built-in workflows and their steps. |
| `POST` | `/api/workflows/runs` | `{ "workflow_id", "input", "collection_id"? }` | An event stream (below). |
| `GET` | `/api/workflows/runs` | | Runs, newest first, without step outputs. |
| `GET` | `/api/workflows/runs/{id}` | | The run with every step's output. |
| `DELETE` | `/api/workflows/runs/{id}` | | `204`. |

## Streaming

`/api/ask` and `/api/workflows/runs` answer with `text/event-stream`. Each
event has a name and a JSON payload whose `type` repeats the name.

Answer events, in order:

| Event | Payload |
| --- | --- |
| `sources` | `{ "citations": [{ "index", "document_id", "title", "path", "excerpt", "score" }] }` |
| `token` | `{ "text" }`, repeated |
| `done` | `{ "answer": { "conversation_id", "message" } }` |

Workflow events, in order:

| Event | Payload |
| --- | --- |
| `run_started` | `{ "run_id", "steps" }` |
| `step_started` | `{ "index", "step_id", "role" }` |
| `token` | `{ "index", "text" }`, repeated |
| `step_finished` | `{ "index", "step_id" }` |
| `run_finished` | `{ "run_id", "status": "completed" \| "failed", "error" }` |

If the request fails before or while streaming, the stream ends with an
`error` event carrying `{ "code", "message" }`.
