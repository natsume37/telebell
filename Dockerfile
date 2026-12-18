# scripts/package.py prepares both self-contained layers offline.
FROM scratch
LABEL org.opencontainers.image.source="https://github.com/natsume37/telebell"
ARG TARGETARCH
ADD dist/layers/${TARGETARCH}.tar /
USER 65532:65532
WORKDIR /
EXPOSE 8787
ENTRYPOINT ["/telebell"]
