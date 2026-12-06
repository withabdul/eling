# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T13:51:39Z`
- **Commit**: `bf9bfe4ddb1643ae1e4380ee48d41a34f66cc72f`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47657168202
- **Inputs**: `mode=fts-only`, `limit=500`, `shards=1`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.774`, `coverage@5 = 0.863`, `recall_all@10 = 0.836`, `any@5 = 0.940`, `NDCG@5 = 0.848`, `misses@50 = 52`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.986 | 0.986 | 1.000 | 1.000 | 0.987 | 0.972 | 0.972 | 1 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.981 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.867 | 0.900 | 0.867 | 0.900 | 0.714 | 0.867 | 0.900 | 0 |
| temporal-reasoning | 127 | 0.672 | 0.718 | 0.835 | 0.843 | 0.659 | 0.504 | 0.598 | 41 |
| multi-session | 121 | 0.888 | 0.938 | 0.983 | 0.992 | 0.883 | 0.744 | 0.860 | 5 |
| **Overall (non-abstention)** | 470 | 0.872 | 0.899 | 0.943 | 0.949 | 0.855 | 0.787 | 0.845 | 47 |
| **Abstention** | 30 | 0.731 | 0.831 | 0.900 | 0.933 | 0.733 | 0.567 | 0.700 | 5 |
| **Overall (full)** | 500 | 0.863 | 0.895 | 0.940 | 0.948 | 0.848 | 0.774 | 0.836 | 52 |

