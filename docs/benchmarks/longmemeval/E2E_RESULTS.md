# LongMemEval-S End-to-End QA Benchmark Results

- **Date (UTC)**: `2026-12-08T08:49:27Z`
- **Commit**: `17f9ba0f131e01ed1775eb223abfcb3df0f7cac8`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/48017344502
- **Inputs**: `source_mode=replay`, `source_receipts=docs/benchmarks/longmemeval/receipts/hybrid-receipts.jsonl`, `limit=500`, `shards=2`, `qa_top_k=10`, `qa_max_context_chars=0`, `answer=openai-compatible/deepseek-v4.1-flash-eoy-holiday`, `judge=openai-compatible/deepseek-v4.1-flash-eoy-holiday`, `answer_thinking_level=medium`, `judge_thinking_level=low`, `llm_delay_ms=250`

### LongMemEval End-to-End QA Benchmark (`openai-compatible/deepseek-v4.1-flash-eoy-holiday (thinking=medium)`, retrieval `openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: End-to-end QA (`merged_receipts`), judge `openai-compatible/deepseek-v4.1-flash-eoy-holiday (thinking=low)`
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `qa_top_k=10`, `N=500`
- **Headline (QA=500, Retrieval=500)**: `QA Acc = 92.2%` (461/500), `parse_fail = 0`, `cov@5 = 0.977`, `cov@10 = 0.992`, `all@5 = 0.946`, `all@10 = 0.984`, `tokens = 14190051 in / 249767 out`

| Question type | n | QA Acc | R@5 (cov@5) | R@10 (cov@10) | all@5 | all@10 | Avg Prompt Tok |
|---|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 95.8% | 1.000 | 1.000 | 1.000 | 1.000 | 28579 |
| single-session-assistant | 56 | 100.0% | 1.000 | 1.000 | 1.000 | 1.000 | 24042 |
| single-session-user | 64 | 95.3% | 1.000 | 1.000 | 1.000 | 1.000 | 28332 |
| single-session-preference | 30 | 90.0% | 0.967 | 1.000 | 0.967 | 1.000 | 29952 |
| temporal-reasoning | 127 | 94.5% | 0.947 | 0.979 | 0.874 | 0.961 | 28753 |
| multi-session | 121 | 82.6% | 0.978 | 0.994 | 0.942 | 0.983 | 28467 |
| **Overall (non-abstention)** | 470 | 92.1% | 0.978 | 0.993 | 0.949 | 0.985 | 28111 |
| **Abstention** | 30 | 93.3% | 0.958 | 0.983 | 0.900 | 0.967 | 28163 |
| **Overall (full)** | 500 | 92.2% | 0.977 | 0.992 | 0.946 | 0.984 | 28114 |

