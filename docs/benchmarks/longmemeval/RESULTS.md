# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T15:46:55Z`
- **Commit**: `0aa7063e7977e602909f9331552833618826f25b`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47668795107
- **Inputs**: `mode=both`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

## Ablation: FTS5-only vs Hybrid (EmbeddingGemma-2 270M Text)

| Config | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| FTS5-only | 0.926 | 0.958 | 0.98 | 0.988 | 0.904 | 0.852 | 0.916 | 9 |
| Hybrid (`embeddinggemma-2`) | 0.969 | 0.988 | 0.998 | 0.998 | 0.952 | 0.928 | 0.972 | 0 |

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.852`, `coverage@5 = 0.926`, `recall_all@10 = 0.916`, `any@5 = 0.980`, `NDCG@5 = 0.904`, `misses@50 = 9`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 0.993 | 1.000 | 1.000 | 0.991 | 0.986 | 0.986 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.983 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.867 | 0.900 | 0.867 | 0.900 | 0.718 | 0.867 | 0.900 | 0 |
| temporal-reasoning | 127 | 0.886 | 0.941 | 0.969 | 0.984 | 0.851 | 0.772 | 0.882 | 2 |
| multi-session | 121 | 0.892 | 0.949 | 0.983 | 0.992 | 0.889 | 0.752 | 0.876 | 5 |
| **Overall (non-abstention)** | 470 | 0.932 | 0.963 | 0.979 | 0.987 | 0.910 | 0.864 | 0.928 | 7 |
| **Abstention** | 30 | 0.831 | 0.881 | 1.000 | 1.000 | 0.808 | 0.667 | 0.733 | 2 |
| **Overall (full)** | 500 | 0.926 | 0.958 | 0.980 | 0.988 | 0.904 | 0.852 | 0.916 | 9 |

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.928`, `coverage@5 = 0.969`, `recall_all@10 = 0.972`, `any@5 = 0.998`, `NDCG@5 = 0.952`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 1.000 | 1.000 | 1.000 | 0.989 | 0.986 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.992 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 1.000 | 1.000 | 1.000 | 1.000 | 0.935 | 1.000 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.931 | 0.967 | 0.992 | 0.992 | 0.916 | 0.850 | 0.929 | 0 |
| multi-session | 121 | 0.966 | 0.988 | 1.000 | 1.000 | 0.944 | 0.909 | 0.967 | 0 |
| **Overall (non-abstention)** | 470 | 0.972 | 0.988 | 0.998 | 0.998 | 0.956 | 0.934 | 0.972 | 0 |
| **Abstention** | 30 | 0.925 | 0.983 | 1.000 | 1.000 | 0.891 | 0.833 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.969 | 0.988 | 0.998 | 0.998 | 0.952 | 0.928 | 0.972 | 0 |

