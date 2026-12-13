.PHONY: verify verify-contracts verify-rust verify-frontend ship

verify:
	python3 scripts/verify.py all

verify-contracts:
	python3 scripts/verify.py contracts

verify-rust:
	python3 scripts/verify.py rust

verify-frontend:
	python3 scripts/verify.py frontend

ship:
	python3 scripts/gitee_mcp.py pr-ship
