FROM python:3.13-slim
RUN python -m pip install --no-cache-dir debugpy==1.8.22
ENTRYPOINT ["python", "-I", "-m", "debugpy.adapter"]
