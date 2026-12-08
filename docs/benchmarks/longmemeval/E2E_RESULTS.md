# LongMemEval-S End-to-End QA Benchmark Results

- **Date (UTC)**: `2026-12-08T06:48:25Z`
- **Commit**: `760d91de773b5c683734bc659ad365ddda0b2d2d`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/48002291336
- **Inputs**: `source_mode=replay`, `source_receipts=docs/benchmarks/longmemeval/receipts/hybrid-receipts.jsonl`, `limit=500`, `shards=2`, `qa_top_k=10`, `qa_max_context_chars=0`, `answer=openai-compatible/deepseek-v4.1-flash-eoy-holiday`, `judge=openai-compatible/deepseek-v4.1-flash-eoy-holiday`, `llm_delay_ms=250`

### LongMemEval End-to-End QA Benchmark (`openai-compatible/deepseek-v4.1-flash-eoy-holiday`, retrieval `openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: End-to-end QA (`merged_receipts`), judge `openai-compatible/deepseek-v4.1-flash-eoy-holiday`
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `qa_top_k=10`, `N=500`
- **Headline (QA=500, Retrieval=500)**: `QA Acc = 83.0%` (415/500), `parse_fail = 0`, `cov@5 = 0.977`, `cov@10 = 0.992`, `all@5 = 0.946`, `all@10 = 0.984`, `tokens = 14177199 in / 52594 out`

| Question type | n | QA Acc | R@5 (cov@5) | R@10 (cov@10) | all@5 | all@10 | Avg Prompt Tok |
|---|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 91.7% | 1.000 | 1.000 | 1.000 | 1.000 | 28554 |
| single-session-assistant | 56 | 100.0% | 1.000 | 1.000 | 1.000 | 1.000 | 24017 |
| single-session-user | 64 | 100.0% | 1.000 | 1.000 | 1.000 | 1.000 | 28307 |
| single-session-preference | 30 | 86.7% | 0.967 | 1.000 | 0.967 | 1.000 | 29927 |
| temporal-reasoning | 127 | 67.7% | 0.947 | 0.979 | 0.874 | 0.961 | 28728 |
| multi-session | 121 | 73.6% | 0.978 | 0.994 | 0.942 | 0.983 | 28442 |
| **Overall (non-abstention)** | 470 | 82.3% | 0.978 | 0.993 | 0.949 | 0.985 | 28086 |
| **Abstention** | 30 | 93.3% | 0.958 | 0.983 | 0.900 | 0.967 | 28138 |
| **Overall (full)** | 500 | 83.0% | 0.977 | 0.992 | 0.946 | 0.984 | 28089 |

