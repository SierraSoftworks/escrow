# This expects a finished `escrow` program for the image's platform in the build context. The release
# workflow builds it first, which is much faster than compiling inside Docker.
FROM ubuntu:24.04

LABEL org.opencontainers.image.source=https://github.com/SierraSoftworks/escrow
LABEL org.opencontainers.image.description="Seal something now, and show later that it never changed."
LABEL org.opencontainers.image.licenses=MIT

RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

ADD ./escrow /usr/local/bin/escrow

WORKDIR /data
VOLUME /data
EXPOSE 8080

ENV ESCROW_CONFIG=/config/config.toml
ENTRYPOINT ["/usr/local/bin/escrow"]
CMD ["serve"]
