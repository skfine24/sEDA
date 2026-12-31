//! Effective sEDA-Routing routing options resolved from project `routing` defaults and CLI flags.
//!
//! Precedence for scalar options: CLI flag > project `routing` value > skill/default.
//! Boolean options are OR-combined (a project default can enable an option, and a CLI flag
//! can enable it for one run; disable project defaults from the project file / Web dialog).

use seda_core::RoutingOptions;

/// CLI overrides for `seda route` (all optional; `None` / `false` = not given on the CLI).
#[derive(Debug, Clone, Default)]
pub struct CliRouteOverrides {
    pub grid: Option<f64>,
    pub passes: Option<usize>,
    pub attempts: Option<usize>,
    pub via_cost: Option<f64>,
    pub via_costs: Option<String>,
    pub soft_penalty: Option<f64>,
    pub seed: Option<u64>,
    pub objective: Option<String>,
    pub auto_neck_down: bool,
    pub auto_neck_down_all: bool,
    pub fine_retry: bool,
    pub microvias: bool,
    pub microvia_diameter: Option<f64>,
    pub microvia_drill: Option<f64>,
    pub via_pairs: Option<String>,
    pub soft_pad_escape: bool,
    pub no_stitch_vias: bool,
    pub no_avoid_plane_voids: bool,
    pub skip_zone_nets: bool,
    pub no_skip_existing: bool,
    pub grids: Option<String>,
    pub seeds: Option<String>,
    pub grid_offset_cells: Option<String>,
    pub direction_penalty: Option<f64>,
    pub pth_transitions: bool,
    pub neck_down_width: Option<f64>,
    pub neck_down_all: bool,
    pub neck_caps: Option<String>,
    pub include_nets: Option<String>,
    pub exclude_nets: Option<String>,
}

/// Fully resolved routing options for one routing run.
#[derive(Debug, Clone)]
pub struct EffectiveRoute {
    pub grid: Option<f64>,
    pub passes: Option<usize>,
    pub attempts: Option<usize>,
    pub via_cost: Option<f64>,
    pub via_costs: Option<String>,
    pub soft_penalty: Option<f64>,
    pub seed: u64,
    pub objective: String,
    pub auto_neck_down: bool,
    pub auto_neck_down_all: bool,
    pub fine_retry: bool,
    pub microvias: bool,
    pub microvia_diameter: Option<f64>,
    pub microvia_drill: Option<f64>,
    pub via_pairs: Option<String>,
    pub soft_pad_escape: bool,
    pub no_stitch_vias: bool,
    pub no_avoid_plane_voids: bool,
    pub skip_zone_nets: bool,
    pub no_skip_existing: bool,
    pub grids: Option<String>,
    pub seeds: Option<String>,
    pub grid_offset_cells: Option<String>,
    pub direction_penalty: Option<f64>,
    pub pth_transitions: bool,
    pub neck_down_width: Option<f64>,
    pub neck_down_all: bool,
    pub neck_caps: Option<String>,
    pub include_nets: Option<String>,
    pub exclude_nets: Option<String>,
}

fn non_empty(v: Option<&String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl EffectiveRoute {
    /// Resolve CLI overrides against project routing defaults and skill fallbacks
    /// (`base_grid` / `base_passes` / `base_via_cost` come from merged design skills).
    pub fn resolve(
        routing: &RoutingOptions,
        cli: &CliRouteOverrides,
        base_grid: Option<f64>,
        base_passes: Option<usize>,
        base_via_cost: Option<f64>,
    ) -> Self {
        let objective = cli
            .objective
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| routing.objective.clone().filter(|s| !s.trim().is_empty()))
            .unwrap_or_else(|| "completion".to_string());
        Self {
            grid: cli.grid.or(routing.grid_mm).or(base_grid),
            passes: cli.passes.or(routing.route_passes).or(base_passes),
            attempts: cli.attempts.or(routing.attempts),
            via_cost: cli.via_cost.or(routing.via_cost).or(base_via_cost),
            via_costs: non_empty(cli.via_costs.as_ref()),
            soft_penalty: cli.soft_penalty.or(routing.soft_penalty),
            seed: cli.seed.or(routing.seed).unwrap_or(1),
            objective,
            auto_neck_down: cli.auto_neck_down || routing.auto_neck_down,
            auto_neck_down_all: cli.auto_neck_down_all || routing.auto_neck_down_all,
            fine_retry: cli.fine_retry || routing.fine_retry,
            microvias: cli.microvias || routing.microvias,
            microvia_diameter: cli.microvia_diameter.or(routing.microvia_diameter),
            microvia_drill: cli.microvia_drill.or(routing.microvia_drill),
            via_pairs: non_empty(cli.via_pairs.as_ref()).or_else(|| non_empty(routing.via_pairs.as_ref())),
            soft_pad_escape: cli.soft_pad_escape || routing.soft_pad_escape,
            no_stitch_vias: cli.no_stitch_vias || routing.no_stitch_vias,
            no_avoid_plane_voids: cli.no_avoid_plane_voids || routing.no_avoid_plane_voids,
            skip_zone_nets: cli.skip_zone_nets || routing.skip_zone_nets,
            no_skip_existing: cli.no_skip_existing,
            grids: non_empty(cli.grids.as_ref()),
            seeds: non_empty(cli.seeds.as_ref()),
            grid_offset_cells: non_empty(cli.grid_offset_cells.as_ref()),
            direction_penalty: cli.direction_penalty,
            pth_transitions: cli.pth_transitions,
            neck_down_width: cli.neck_down_width,
            neck_down_all: cli.neck_down_all,
            neck_caps: non_empty(cli.neck_caps.as_ref()),
            include_nets: non_empty(cli.include_nets.as_ref()),
            exclude_nets: non_empty(cli.exclude_nets.as_ref()),
        }
    }

    /// Flags accepted by both `seda-routing plan` and `seda-routing optimize`.
    fn push_common_flags(&self, args: &mut Vec<String>) {
        if self.auto_neck_down_all {
            args.push("--auto-neck-down-all".into());
        }
        if self.skip_zone_nets {
            args.push("--skip-zone-nets".into());
        }
        if self.no_skip_existing {
            args.push("--no-skip-existing".into());
        }
        if let Some(n) = &self.include_nets {
            args.extend(["--include-nets".into(), n.clone()]);
        }
        if let Some(n) = &self.exclude_nets {
            args.extend(["--exclude-nets".into(), n.clone()]);
        }
        if self.microvias {
            args.push("--microvias".into());
        }
        if let Some(d) = self.microvia_diameter {
            args.extend(["--microvia-diameter".into(), d.to_string()]);
        }
        if let Some(d) = self.microvia_drill {
            args.extend(["--microvia-drill".into(), d.to_string()]);
        }
        if let Some(p) = &self.via_pairs {
            args.extend(["--via-pairs".into(), p.clone()]);
        }
        if self.soft_pad_escape {
            args.push("--soft-pad-escape".into());
        }
        if self.no_stitch_vias {
            args.push("--no-stitch-vias".into());
        }
        if self.no_avoid_plane_voids {
            args.push("--no-avoid-plane-voids".into());
        }
    }

    /// Flags for `seda-routing plan` (placement and/or routing stage).
    pub fn push_plan_flags(&self, args: &mut Vec<String>) {
        if self.auto_neck_down {
            args.push("--auto-neck-down".into());
        }
        if self.fine_retry {
            args.push("--fine-retry".into());
        }
        if let Some(w) = self.neck_down_width {
            args.extend(["--neck-down-width".into(), w.to_string()]);
        }
        if self.neck_down_all {
            args.push("--neck-down-all".into());
        }
        if let Some(v) = &self.grid_offset_cells {
            args.extend(["--grid-offset-cells".into(), v.clone()]);
        }
        if let Some(v) = self.direction_penalty {
            args.extend(["--direction-penalty".into(), v.to_string()]);
        }
        if self.pth_transitions {
            args.push("--pth-transitions".into());
        }
        self.push_common_flags(args);
    }

    /// Flags for `seda-routing optimize` (multi-strategy routing; `--rescue` replaces
    /// `--auto-neck-down`).
    pub fn push_optimize_flags(&self, args: &mut Vec<String>) {
        if self.auto_neck_down {
            args.push("--rescue".into());
        }
        if let Some(v) = &self.grids {
            args.extend(["--grids".into(), v.clone()]);
        }
        if let Some(v) = &self.seeds {
            args.extend(["--seeds".into(), v.clone()]);
        }
        self.push_common_flags(args);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_defaults_apply_when_cli_is_empty() {
        let routing = RoutingOptions {
            grid_mm: Some(0.2),
            route_passes: Some(16),
            attempts: Some(4),
            via_cost: Some(10.0),
            soft_penalty: Some(35.0),
            seed: Some(9),
            objective: Some("vias".into()),
            auto_neck_down: true,
            auto_neck_down_all: true,
            fine_retry: true,
            microvias: true,
            microvia_diameter: Some(0.3),
            microvia_drill: Some(0.15),
            via_pairs: Some("F.Cu:In1.Cu".into()),
            soft_pad_escape: true,
            no_stitch_vias: true,
            no_avoid_plane_voids: true,
            skip_zone_nets: true,
            strategy: Some("optimize".into()),
        };
        let eff = EffectiveRoute::resolve(&routing, &CliRouteOverrides::default(), Some(0.25), Some(12), Some(12.0));
        assert_eq!(eff.grid, Some(0.2));
        assert_eq!(eff.passes, Some(16));
        assert_eq!(eff.attempts, Some(4));
        assert_eq!(eff.via_cost, Some(10.0));
        assert_eq!(eff.soft_penalty, Some(35.0));
        assert_eq!(eff.seed, 9);
        assert_eq!(eff.objective, "vias");
        assert!(eff.auto_neck_down && eff.auto_neck_down_all && eff.fine_retry && eff.microvias);
        assert!(eff.soft_pad_escape && eff.no_stitch_vias && eff.no_avoid_plane_voids && eff.skip_zone_nets);
        assert_eq!(eff.microvia_diameter, Some(0.3));
        assert_eq!(eff.microvia_drill, Some(0.15));
        assert_eq!(eff.via_pairs.as_deref(), Some("F.Cu:In1.Cu"));
    }

    #[test]
    fn cli_overrides_project_defaults() {
        let routing = RoutingOptions {
            grid_mm: Some(0.2),
            seed: Some(9),
            objective: Some("vias".into()),
            ..Default::default()
        };
        let cli = CliRouteOverrides {
            grid: Some(0.3),
            seed: Some(2),
            objective: Some("width".into()),
            ..Default::default()
        };
        let eff = EffectiveRoute::resolve(&routing, &cli, Some(0.25), None, None);
        assert_eq!(eff.grid, Some(0.3));
        assert_eq!(eff.seed, 2);
        assert_eq!(eff.objective, "width");
        // defaults when nothing is configured
        let eff = EffectiveRoute::resolve(&RoutingOptions::default(), &CliRouteOverrides::default(), None, None, None);
        assert_eq!(eff.seed, 1);
        assert_eq!(eff.objective, "completion");
        assert_eq!(eff.grid, None);
    }

    #[test]
    fn plan_flags_include_new_routing_options() {
        let routing = RoutingOptions {
            auto_neck_down: true,
            auto_neck_down_all: true,
            fine_retry: true,
            skip_zone_nets: true,
            microvias: true,
            microvia_diameter: Some(0.3),
            microvia_drill: Some(0.15),
            via_pairs: Some("F.Cu:In1.Cu".into()),
            soft_pad_escape: true,
            no_stitch_vias: true,
            no_avoid_plane_voids: true,
            ..Default::default()
        };
        let cli = CliRouteOverrides {
            neck_down_width: Some(0.2),
            neck_down_all: true,
            no_skip_existing: true,
            grid_offset_cells: Some("0.5,0".into()),
            direction_penalty: Some(1.4),
            pth_transitions: true,
            include_nets: Some("GND,LED".into()),
            exclude_nets: Some("VCC".into()),
            ..Default::default()
        };
        let eff = EffectiveRoute::resolve(&routing, &cli, None, None, None);
        let mut args = Vec::new();
        eff.push_plan_flags(&mut args);
        let s = args.join(" ");
        for needle in [
            "--auto-neck-down",
            "--auto-neck-down-all",
            "--fine-retry",
            "--neck-down-width 0.2",
            "--neck-down-all",
            "--grid-offset-cells 0.5,0",
            "--direction-penalty 1.4",
            "--pth-transitions",
            "--skip-zone-nets",
            "--no-skip-existing",
            "--include-nets GND,LED",
            "--exclude-nets VCC",
            "--microvias",
            "--microvia-diameter 0.3",
            "--microvia-drill 0.15",
            "--via-pairs F.Cu:In1.Cu",
            "--soft-pad-escape",
            "--no-stitch-vias",
            "--no-avoid-plane-voids",
        ] {
            assert!(s.contains(needle), "missing {needle} in: {s}");
        }
        assert!(!s.contains("--rescue"), "plan must use --auto-neck-down, not --rescue");
    }

    #[test]
    fn optimize_flags_use_rescue_grids_seeds() {
        let routing = RoutingOptions {
            auto_neck_down: true,
            auto_neck_down_all: true,
            skip_zone_nets: true,
            microvias: true,
            ..Default::default()
        };
        let cli = CliRouteOverrides {
            grids: Some("0.2,0.25".into()),
            seeds: Some("2,3".into()),
            no_skip_existing: true,
            include_nets: Some("GND".into()),
            ..Default::default()
        };
        let eff = EffectiveRoute::resolve(&routing, &cli, None, None, None);
        let mut args = Vec::new();
        eff.push_optimize_flags(&mut args);
        let s = args.join(" ");
        for needle in [
            "--rescue",
            "--grids 0.2,0.25",
            "--seeds 2,3",
            "--auto-neck-down-all",
            "--skip-zone-nets",
            "--no-skip-existing",
            "--include-nets GND",
            "--microvias",
        ] {
            assert!(s.contains(needle), "missing {needle} in: {s}");
        }
        assert!(!s.contains("--auto-neck-down "), "optimize must not pass plan-only --auto-neck-down");
        assert!(!s.contains("--fine-retry"), "optimize has no --fine-retry");
    }

    #[test]
    fn empty_strings_are_ignored() {
        let routing = RoutingOptions {
            objective: Some("  ".into()),
            via_pairs: Some("".into()),
            ..Default::default()
        };
        let cli = CliRouteOverrides {
            objective: Some("".into()),
            via_pairs: Some("  ".into()),
            ..Default::default()
        };
        let eff = EffectiveRoute::resolve(&routing, &cli, None, None, None);
        assert_eq!(eff.objective, "completion");
        assert_eq!(eff.via_pairs, None);
    }
}
