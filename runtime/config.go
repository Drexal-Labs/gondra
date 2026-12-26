package runtime

import (
	"errors"
	"fmt"
	"math"
	"os"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/pelletier/go-toml/v2"
)

// File settings remain unexpanded until the selected profile and environment
// overrides are known. An inactive profile can refer to secrets absent locally.
type configSection struct {
	Database struct {
		URL      *string `toml:"url"`
		Provider *string `toml:"provider"`
	} `toml:"database"`
	Logging struct {
		Queries     any `toml:"queries"`
		SlowQueryMS any `toml:"slow_query_ms"`
	} `toml:"logging"`
	Pool struct {
		Max any `toml:"max_conns"`
		Min any `toml:"min_conns"`
	} `toml:"pool"`
	Environments map[string]configSection `toml:"environments"`
}

func loadFile() (configSection, error) {
	var file configSection
	path, explicit := os.LookupEnv("GONDRA_CONFIG")
	if !explicit {
		path = "gondra.toml"
	}
	data, err := os.ReadFile(path)
	if !explicit && errors.Is(err, os.ErrNotExist) {
		return file, nil
	}
	if err != nil {
		return file, fmt.Errorf("read Gondra config: %w", err)
	}
	if err := toml.Unmarshal(data, &file); err != nil {
		var decode *toml.DecodeError
		if errors.As(err, &decode) {
			line, col := decode.Position()
			return configSection{}, fmt.Errorf("%s:%d:%d: invalid TOML configuration", path, line, col)
		}
		return configSection{}, fmt.Errorf("%s: invalid TOML configuration", path)
	}
	env := os.Getenv("GONDRA_ENV")
	if env == "" {
		env = "development"
	}
	profile, found := file.Environments[env]
	if !found && env != "development" {
		return configSection{}, errors.New("unknown Gondra configuration environment")
	}
	if profile.Database.Provider != nil {
		file.Database.Provider = profile.Database.Provider
	}
	if profile.Database.URL != nil {
		file.Database.URL = profile.Database.URL
	}
	if profile.Logging.Queries != nil {
		file.Logging.Queries = profile.Logging.Queries
	}
	if profile.Logging.SlowQueryMS != nil {
		file.Logging.SlowQueryMS = profile.Logging.SlowQueryMS
	}
	if profile.Pool.Max != nil {
		file.Pool.Max = profile.Pool.Max
	}
	if profile.Pool.Min != nil {
		file.Pool.Min = profile.Pool.Min
	}
	if file.Database.Provider != nil {
		provider, err := expandSetting(*file.Database.Provider)
		if err != nil {
			return configSection{}, err
		}
		if provider != "postgresql" {
			return configSection{}, errors.New("database.provider must be postgresql")
		}
	}
	return file, nil
}

var envVariable = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`)

func expandSetting(value string) (string, error) {
	var result strings.Builder
	for {
		before, after, ok := strings.Cut(value, "${")
		result.WriteString(before)
		if !ok {
			break
		}
		name, rest, ok := strings.Cut(after, "}")
		if !ok || !envVariable.MatchString(name) {
			return "", errors.New("invalid environment substitution in Gondra config")
		}
		replacement, ok := os.LookupEnv(name)
		if !ok {
			return "", fmt.Errorf("set %s for Gondra config", name)
		}
		result.WriteString(replacement)
		value = rest
	}
	return result.String(), nil
}

func setting(value any, env string) (string, bool, error) {
	if override, ok := os.LookupEnv(env); ok {
		return override, true, nil
	}
	switch v := value.(type) {
	case nil:
		return "", false, nil
	case string:
		s, err := expandSetting(v)
		return s, true, err
	case int64:
		return strconv.FormatInt(v, 10), true, nil
	case bool:
		return strconv.FormatBool(v), true, nil
	default:
		return "", false, fmt.Errorf("invalid value for %s", env)
	}
}
func integerSetting(value any, env string, min, max int64) (int64, error) {
	s, ok, err := setting(value, env)
	if err != nil || !ok {
		return 0, err
	}
	n, err := strconv.ParseInt(s, 10, 64)
	if err != nil || n < min || n > max {
		return 0, fmt.Errorf("%s must be an integer between %d and %d", env, min, max)
	}
	return n, nil
}

// ConnectionSettings resolves an explicit URL, the datasource environment and
// gondra.toml. An explicit Options value replaces file and environment options.
func ConnectionSettings(datasourceEnv, url string, explicit *Options) (string, Options, error) {
	options := Options{}
	if url == "" {
		url = os.Getenv(datasourceEnv)
	}
	if url != "" && explicit != nil {
		return url, *explicit, explicit.validate()
	}
	file, err := loadFile()
	if err != nil {
		return "", options, err
	}
	if url == "" && file.Database.URL != nil {
		url, err = expandSetting(*file.Database.URL)
		if err != nil {
			return "", options, err
		}
	}
	if url == "" {
		return "", options, fmt.Errorf("supply a database URL, set %s, or configure database.url", datasourceEnv)
	}
	if explicit != nil {
		return url, *explicit, explicit.validate()
	}
	if value, set, err := setting(file.Logging.Queries, "GONDRA_QUERY_LOG"); err != nil {
		return "", options, err
	} else if set {
		options.Debug, err = strconv.ParseBool(value)
		if err != nil {
			return "", options, errors.New("GONDRA_QUERY_LOG must be a boolean")
		}
	}
	ms, err := integerSetting(file.Logging.SlowQueryMS, "GONDRA_SLOW_QUERY_MS", 0, math.MaxInt64/int64(time.Millisecond))
	if err != nil {
		return "", options, err
	}
	options.SlowQuery = time.Duration(ms) * time.Millisecond
	max, err := integerSetting(file.Pool.Max, "GONDRA_POOL_MAX_CONNS", 1, math.MaxInt32)
	if err != nil {
		return "", options, err
	}
	options.MaxConns = int32(max)
	min, err := integerSetting(file.Pool.Min, "GONDRA_POOL_MIN_CONNS", 0, math.MaxInt32)
	if err != nil {
		return "", options, err
	}
	options.MinConns = int32(min)
	return url, options, options.validate()
}
