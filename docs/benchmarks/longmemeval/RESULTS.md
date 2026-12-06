# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T16:03:39Z`
- **Commit**: `62fdd891a23fcd7873e88e6d6f9e9efa8c5d0685`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47670513683
- **Inputs**: `mode=hybrid`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.940`, `coverage@5 = 0.971`, `recall_all@10 = 0.984`, `any@5 = 0.994`, `NDCG@5 = 0.957`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 1.000 | 1.000 | 1.000 | 0.990 | 0.986 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.986 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.933 | 1.000 | 0.933 | 1.000 | 0.872 | 0.933 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.938 | 0.976 | 0.992 | 0.992 | 0.926 | 0.866 | 0.961 | 0 |
| multi-session | 121 | 0.978 | 0.994 | 1.000 | 1.000 | 0.962 | 0.942 | 0.983 | 0 |
| **Overall (non-abstention)** | 470 | 0.972 | 0.992 | 0.994 | 0.998 | 0.959 | 0.943 | 0.985 | 0 |
| **Abstention** | 30 | 0.958 | 0.983 | 1.000 | 1.000 | 0.923 | 0.900 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.971 | 0.992 | 0.994 | 0.998 | 0.957 | 0.940 | 0.984 | 0 |

