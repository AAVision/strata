# GitHub Actions workflows (staged)

These workflow files could not be written straight into `.github/workflows/` from the development environment, which protects that folder. To install them:

```bash
mkdir -p .github/workflows
cp ci/github-workflows/ci.yml ci/github-workflows/bench.yml .github/workflows/
```

Both are marked **NOT YET EXECUTED ON A NATIVE RUNNER**. Once they are in `.github/workflows/` and you push, they will run on GitHub. Pushing is your decision.
