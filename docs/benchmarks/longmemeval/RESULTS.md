# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T15:53:17Z`
- **Commit**: `90a22bcd88c7458b5b5286ab4f31236475a18048`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47669473108
- **Inputs**: `mode=hybrid`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.944`, `coverage@5 = 0.974`, `recall_all@10 = 0.984`, `any@5 = 0.996`, `NDCG@5 = 0.957`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 1.000 | 1.000 | 1.000 | 1.000 | 0.993 | 1.000 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.979 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.967 | 1.000 | 0.967 | 1.000 | 0.890 | 0.967 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.942 | 0.979 | 0.992 | 0.992 | 0.927 | 0.874 | 0.961 | 0 |
| multi-session | 121 | 0.974 | 0.994 | 1.000 | 1.000 | 0.958 | 0.934 | 0.983 | 0 |
| **Overall (non-abstention)** | 470 | 0.975 | 0.993 | 0.996 | 0.998 | 0.959 | 0.947 | 0.985 | 0 |
| **Abstention** | 30 | 0.958 | 0.983 | 1.000 | 1.000 | 0.926 | 0.900 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.974 | 0.992 | 0.996 | 0.998 | 0.957 | 0.944 | 0.984 | 0 |

