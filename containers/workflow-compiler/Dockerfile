# Supply the architecture-specific Python base from containers/images.lock.json.
ARG BASE_IMAGE=scratch
FROM ${BASE_IMAGE}
COPY --chmod=0444 compiler.py /usr/local/lib/koolade_workflow_compiler.py
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/python3", "-I", "-B", "/usr/local/lib/koolade_workflow_compiler.py"]
