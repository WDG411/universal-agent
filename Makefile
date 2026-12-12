.PHONY: verify verify-backend verify-frontend

verify:
	python3 scripts/verify.py all

verify-backend:
	python3 scripts/verify.py backend

verify-frontend:
	python3 scripts/verify.py frontend
