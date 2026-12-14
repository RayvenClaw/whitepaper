# Toolchain image for typechecking and building the web GUI (CI and local gates). Never shipped.
FROM node:26-slim
ENV npm_config_update_notifier=false npm_config_fund=false
ENV npm_config_cache=/tmp/npm-cache
USER 1000:1000
WORKDIR /src/frontend
