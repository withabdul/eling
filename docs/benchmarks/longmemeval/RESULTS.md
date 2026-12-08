# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-08T11:41:29Z`
- **Commit**: `b99942bfbad44a1c68e442f548b745ada14aaf89`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/48051869153
- **Inputs**: `mode=both`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

## Ablation: FTS5-only vs Hybrid (EmbeddingGemma-2 270M Text)

| Config | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| FTS5-only | 0.929 | 0.961 | 0.98 | 0.99 | 0.913 | 0.854 | 0.918 | 10 |
| Hybrid (`embeddinggemma-2`) | 0.977 | 0.993 | 0.996 | 0.998 | 0.96 | 0.946 | 0.986 | 0 |

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.854`, `coverage@5 = 0.929`, `recall_all@10 = 0.918`, `any@5 = 0.980`, `NDCG@5 = 0.913`, `misses@50 = 10`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 0.993 | 1.000 | 1.000 | 0.990 | 0.986 | 0.986 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 0.984 | 1.000 | 0.984 | 1.000 | 0.975 | 0.984 | 1.000 | 0 |
| single-session-preference | 30 | 0.933 | 0.933 | 0.933 | 0.933 | 0.784 | 0.933 | 0.933 | 0 |
| temporal-reasoning | 127 | 0.888 | 0.941 | 0.969 | 0.984 | 0.872 | 0.764 | 0.882 | 3 |
| multi-session | 121 | 0.892 | 0.949 | 0.975 | 0.992 | 0.892 | 0.752 | 0.876 | 5 |
| **Overall (non-abstention)** | 470 | 0.934 | 0.966 | 0.979 | 0.989 | 0.919 | 0.864 | 0.930 | 8 |
| **Abstention** | 30 | 0.847 | 0.881 | 1.000 | 1.000 | 0.822 | 0.700 | 0.733 | 2 |
| **Overall (full)** | 500 | 0.929 | 0.961 | 0.980 | 0.990 | 0.913 | 0.854 | 0.918 | 10 |

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.946`, `coverage@5 = 0.977`, `recall_all@10 = 0.986`, `any@5 = 0.996`, `NDCG@5 = 0.960`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 1.000 | 1.000 | 1.000 | 1.000 | 0.993 | 1.000 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.990 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.967 | 1.000 | 0.967 | 1.000 | 0.909 | 0.967 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.948 | 0.979 | 0.992 | 0.992 | 0.926 | 0.866 | 0.961 | 0 |
| multi-session | 121 | 0.980 | 0.994 | 1.000 | 1.000 | 0.962 | 0.950 | 0.983 | 0 |
| **Overall (non-abstention)** | 470 | 0.979 | 0.993 | 0.996 | 0.998 | 0.962 | 0.949 | 0.985 | 0 |
| **Abstention** | 30 | 0.958 | 1.000 | 1.000 | 1.000 | 0.925 | 0.900 | 1.000 | 0 |
| **Overall (full)** | 500 | 0.977 | 0.993 | 0.996 | 0.998 | 0.960 | 0.946 | 0.986 | 0 |

