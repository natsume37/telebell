# scripts/package.py prepares both self-contained layers offline.
FROM scratch
ARG TARGETARCH
ADD dist/layers/${TARGETARCH}.tar /
USER 65532:65532
WORKDIR /
EXPOSE 8787
ENTRYPOINT ["/telebell"]
