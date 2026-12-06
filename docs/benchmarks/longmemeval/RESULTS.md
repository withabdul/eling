# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T16:11:51Z`
- **Commit**: `589b96c47f3a4de69ba57af49124e6e92679c1e8`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47671369870
- **Inputs**: `mode=hybrid`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.946`, `coverage@5 = 0.975`, `recall_all@10 = 0.984`, `any@5 = 0.996`, `NDCG@5 = 0.957`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 1.000 | 1.000 | 1.000 | 1.000 | 0.994 | 1.000 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.985 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.967 | 1.000 | 0.967 | 1.000 | 0.896 | 0.967 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.943 | 0.976 | 0.992 | 0.992 | 0.927 | 0.882 | 0.961 | 0 |
| multi-session | 121 | 0.974 | 0.994 | 1.000 | 1.000 | 0.957 | 0.934 | 0.983 | 0 |
| **Overall (non-abstention)** | 470 | 0.976 | 0.992 | 0.996 | 0.998 | 0.960 | 0.949 | 0.985 | 0 |
| **Abstention** | 30 | 0.958 | 0.983 | 1.000 | 1.000 | 0.921 | 0.900 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.975 | 0.992 | 0.996 | 0.998 | 0.957 | 0.946 | 0.984 | 0 |

