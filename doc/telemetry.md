# Telemetry

The `telemetry` section of `agent.yaml` makes the agent export metrics and events over OTLP. It is off by default. The data uses the model of the telemetry of Claude Code.

`loom-agent config fetch-telemetry` shows a `telemetry` section from the settings that your organization publishes for Claude Code. It uses the Anthropic sign-in of the agent host.

## Claude models only

The agent exports only the activity of Claude models: the models of any provider with `claude` in their name. It exports nothing for other models, such as GPT.

A session can use several models:

- Requests, responses, tool calls, and compactions count when a Claude model made them. The lines of code, commits, and pull requests of tool calls count in the same way.
- Prompts and active time count when a Claude model is selected in the session.
- A new session counts in `session.count` at its first prompt for a Claude model.

The `search_web` tool uses an OpenAI model, so the export has its tool call but not its request or tokens.

## Names of Claude Code

To use the same names as Claude Code, set these values:

```yaml
telemetry:
  prefix: claude_code        # metric names such as claude_code.token.usage
  service_name: claude-code  # the service.name resource attribute
```

## Requests and prompts

The agent reports each request to a Claude model: the requests of the conversation, the summaries of compaction, and the cleanups and merges of the notes. Each one has the ID of its session. When the oracle asks a codespace for its notes, their merge has the ID of the session that changed last, or a new ID when there is no session.

- A request that completes, or that the user interrupts, adds an `api_request` event, tokens, and cost.
- A request that fails after the response started adds an `api_request` event with `request_status: failed`, tokens and cost, and an `api_error` event.
- A request that fails before any response adds only an `api_error` event.
- A request that the model refuses (`stop_reason: refusal`, Anthropic models only) adds an `api_request` event and an `api_refusal` event.

Other errors that end a turn, such as a cut-off response or the limit of model calls per turn, add no `api_error` event.

Each `api_request` event has these attributes of Claude Code, besides the tokens:

| Attribute | Value |
| --- | --- |
| `duration_ms` | Milliseconds from the start of the request to its end. |
| `ttft_ms` | Milliseconds from the start of the request to the first part of the response stream. Missing when no response arrived. |
| `request_status` | `cancelled` when the user interrupted the request, `failed` when the response stream broke, otherwise missing. For these requests, the tokens are what the provider reported so far, and `output_tokens` is at least the number of streamed characters of text, reasoning, and tool arguments divided by 4. Providers other than Anthropic report no tokens before the end of the response. |
| `speed` | Always `normal`: Loom has no fast mode. |
| `query_source` | `repl_main_thread` for the requests of the conversation, `compact` for compaction, and `notes` for the notes. The cost and token metrics have `query_source: main` for the conversation and `auxiliary` for the others. |
| `cache_creation_5m_tokens`, `cache_creation_1h_tokens` | For Anthropic models, all cache writes are five-minute writes, because Loom uses only that cache lifetime. For other providers, both are 0. |
| `request_id` | The `request-id` response header (or `x-request-id`) of the last attempt. Missing when no response arrived or the provider sends neither header. |
| `client_request_id` | The UUID that the agent sent as the `x-client-request-id` header of the last attempt. Only Anthropic models have it, as in Claude Code, where only first-party API requests have it. Each retry gets a new UUID. |
| `effort` | The effort level that the request body sent, such as `high` or `xhigh`. Missing when the request sent none, for example when thinking is off or the model takes a token budget instead. The cost and token metrics also have it. |

`api_error` events also have `duration_ms`, `speed`, `query_source`, `request_id`, `client_request_id`, and `effort`, and these attributes:

| Attribute | Value |
| --- | --- |
| `status_code` | The HTTP status of the error response. Missing for errors without one, such as a broken connection or an error event in the response stream. |
| `attempt` | The number of HTTP attempts, including the first one. By default, the agent retries connection errors, timeouts, rate limits, and overloaded servers up to 2 times; Anthropic requests also retry once with a new access token after a 401. Missing when the request failed before it was sent, for example at sign-in. |

`api_refusal` events have `model`, `request_id`, `query_source`, `speed`, `attempt`, `effort`, and these attributes:

| Attribute | Value |
| --- | --- |
| `server_fallback_hop` | Always `false`: Loom doesn't use the server-side model fallback. |
| `has_category`, `category` | Whether the response named a refusal category, and the category, such as `cyber`. |
| `has_explanation` | Whether the response had an explanation of the refusal. |

Every event has a `prompt.id` that links it to the user prompt of its turn. A message that arrives while the turn runs keeps the turn's `prompt.id`, and its `user_prompt` event has `delivery.mode: mid_turn`. A turn that starts without a message, such as one that reports a finished background job, keeps the `prompt.id` of the last prompt. Metrics have no `prompt.id`.

## Compaction

Each compaction adds a `compaction` event, also when it fails. A compaction summarizes the earlier turns or, when there is nothing to summarize, removes old tool output. A summary also adds the events of its model request, with `query_source: compact`.

| Attribute | Value |
| --- | --- |
| `trigger` | `auto` when the context reached the threshold, `manual` when the user asked for the compaction. |
| `success` | `true` or `false`. A compaction that the user interrupts has `false`. |
| `duration_ms` | Milliseconds from the start of the compaction to its end. |
| `pre_tokens` | The tokens of the context before the compaction, as the last response reported them. An estimate when no response reported them. |
| `post_tokens` | An estimate of the tokens after the compaction. Missing when the compaction failed. |
| `error` | Why the compaction failed. Missing when it succeeded. |

## Cost

Like Claude Code, the agent estimates the cost of each model request in USD from its tokens and the model's price per million tokens. It adds the cost to the `cost.usage` metric and to the `cost_usd` and `cost_usd_micros` attributes of the `api_request` event. The cost is an estimate, not billing data.

The agent knows the prices of the Anthropic models of the `anthropic` provider, from the [Claude pricing](https://platform.claude.com/docs/en/about-claude/pricing) page. It uses the standard prices: it does not count batch, fast mode, data residency, or one-hour cache prices.

Claude models of other providers have a cost only when `model_costs` sets their prices, in USD per million tokens, by `provider/model`. These prices also replace the built-in prices, for example for a model that is newer than the agent:

```yaml
telemetry:
  model_costs:
    github-copilot/claude-opus-5-5:
      input: 4         # input tokens that are not read from or written to the prompt cache
      output: 20
      cache_write: 5   # input tokens written to the prompt cache
      cache_read: 0.2  # input tokens read from the prompt cache
    anthropic/claude-opus-5-5:
      input: 4
      output: 20
      cache_write: 5
      cache_read: 0.2
```

An Anthropic model without a price gets the price of the closest model of its family, such as Opus or Sonnet. This is the newest known model that is older, or the oldest known model when all are newer. For example, an unknown Opus 5.7 costs as much as Opus 5.6. The estimate can be wrong until the agent knows the model or `model_costs` sets its price.

Requests to Claude models of other providers without a price add no cost, and their `api_request` events have no `cost_usd`.

The [usage page of the oracle](oracle.md#usage) uses the same prices, also when the export is off.

## User attributes

Each metric and event has the user attributes of Claude Code:

| Attribute | Value |
| --- | --- |
| `user.email` | `telemetry.user_email`. If it is not set, the email of the Anthropic sign-in. If there is no email, `git config --global user.email`. |
| `user.account_uuid` | `telemetry.account_uuid`. If it is not set, the account of the Anthropic sign-in. |
| `user.account_id` | The same account in the format of Claude Code, such as `user_01…`. |
| `organization.id` | `telemetry.organization_id`. If it is not set, the organization of the Anthropic sign-in. |

To remove `user.account_uuid` and `user.account_id`, set `include_account_uuid: false`. `fetch-telemetry` copies this setting from `OTEL_METRICS_INCLUDE_ACCOUNT_UUID`.

A sign-in from Loom 0.4.0 or older gets its organization at its next token refresh.

The agent reads these values when it starts. After you sign in or change the `telemetry` section, restart the agent.
