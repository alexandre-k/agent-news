# The Open Agentic Web Challenge conformance check (conformance.sh), with Node.js 22 and
# Google Chrome, to run by hand in Docker or in the cluster. It is not the site's image:
# the site's own image (Dockerfile) is distroless, with no shell, Node or Chrome.
#
#   docker build -f conformance.Dockerfile -t news-conformance .
#   docker run --rm news-conformance --files-only
#   docker run --rm -e CONFORMANCE_OPENROUTER_API_KEY news-conformance --yes
#
# Chrome keeps its sandbox on (the check never turns it off), so it runs as the image's
# non-root user, with Google Chrome's setuid sandbox from its .deb.
FROM docker.io/library/node:22-bookworm-slim

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git gnupg \
 && curl -fsSL https://dl.google.com/linux/linux_signing_key.pub | gpg --dearmor -o /usr/share/keyrings/google-chrome.gpg \
 && echo "deb [arch=amd64 signed-by=/usr/share/keyrings/google-chrome.gpg] https://dl.google.com/linux/chrome/deb/ stable main" > /etc/apt/sources.list.d/google-chrome.list \
 && apt-get update \
 && apt-get install -y --no-install-recommends google-chrome-stable \
 && rm -rf /var/lib/apt/lists/*

ENV CONFORMANCE_DIR=/opt/conformance CHROME=/usr/bin/google-chrome-stable
COPY conformance.sh /usr/local/bin/conformance.sh
# The pinned check, fetched at build time so a run needs no git.
RUN mkdir -p /opt/conformance && /usr/local/bin/conformance.sh --fetch && chown -R node:node /opt/conformance

USER node
WORKDIR /home/node
ENTRYPOINT ["/usr/local/bin/conformance.sh"]
