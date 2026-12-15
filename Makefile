.PHONY: verify verify-contracts verify-rust verify-frontend

verify: verify-contracts verify-rust verify-frontend

verify-contracts:
	test -f contracts/openapi.yaml
	test -f deploy/migrations/001_schema.sql
	protoc -Icontracts/proto --descriptor_set_out=/tmp/agent-react-contracts.pb $$(find contracts/proto -name '*.proto' | sort)
	rm -f /tmp/agent-react-contracts.pb

verify-rust:
	RUSTFLAGS="-D warnings" cargo test --workspace

verify-frontend:
	cd frontend && npx tsc -b && npx eslint src && npm test -- --run
