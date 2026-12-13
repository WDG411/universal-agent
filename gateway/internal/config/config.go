package config

import (
	"errors"
	"os"
	"strings"
)

// Config holds runtime settings for the Go control-plane gateway.
type Config struct {
	ListenAddr   string
	AppSecretKey string
	GitSHA       *string
	DeployedAt   *string
}

func envOptional(key string) *string {
	v := strings.TrimSpace(os.Getenv(key))
	if v == "" {
		return nil
	}
	return &v
}

// LoadFromEnv loads gateway configuration from environment variables.
func LoadFromEnv() (Config, error) {
	addr := strings.TrimSpace(os.Getenv("GATEWAY_LISTEN_ADDR"))
	if addr == "" {
		addr = "127.0.0.1:18000"
	}
	secret := strings.TrimSpace(os.Getenv("APP_SECRET_KEY"))
	if secret != "" && len(secret) < 32 {
		return Config{}, errors.New("APP_SECRET_KEY must be at least 32 characters when set")
	}
	return Config{
		ListenAddr:   addr,
		AppSecretKey: secret,
		GitSHA:       envOptional("APP_GIT_SHA"),
		DeployedAt:   envOptional("APP_DEPLOYED_AT"),
	}, nil
}
