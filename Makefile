.PHONY: verify verify-contracts verify-gateway verify-voice verify-ai verify-frontend ship

verify:
	python3 scripts/verify.py all

verify-contracts:
	python3 scripts/verify.py contracts

verify-gateway:
	python3 scripts/verify.py gateway

verify-voice:
	python3 scripts/verify.py voice

verify-ai:
	python3 scripts/verify.py ai

verify-frontend:
	python3 scripts/verify.py frontend

ship:
	python3 scripts/gitee_mcp.py pr-ship
