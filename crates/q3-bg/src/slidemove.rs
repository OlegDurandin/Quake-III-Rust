//! Sliding and stair stepping, part of the player movement
//! (`bg_slidemove.c`).
//!
//! input: origin, velocity, bounds, groundPlane, trace function;
//! output: origin, velocity, impacts, stairup boolean.

use crate::pmove::{Pm, PmoveEnv, pm_clip_velocity};
use crate::*;
use q3_shared::com_printf;
use q3_shared::math::Vec3;

const MAX_CLIP_PLANES: usize = 5;

impl<E: PmoveEnv + ?Sized> Pm<'_, '_, E> {
    /// `PM_SlideMove`: returns true if the velocity was clipped in some way.
    ///
    /// ioq3 fix: `endVelocity` (uninitialized in C without gravity) is only
    /// clipped and copied when `gravity` is set.
    pub(crate) fn slide_move(&mut self, gravity: bool) -> bool {
        let numbumps = 4;
        let mut planes = [Vec3::ZERO; MAX_CLIP_PLANES];
        let mut end_velocity = Vec3::ZERO;
        let mut end_clip_velocity = Vec3::ZERO;

        let mut primal_velocity = self.pm.ps.velocity;

        if gravity {
            end_velocity = self.pm.ps.velocity;
            end_velocity[2] -= self.pm.ps.gravity as f32 * self.pml.frametime;
            self.pm.ps.velocity[2] = (self.pm.ps.velocity[2] + end_velocity[2]) * 0.5;
            primal_velocity[2] = end_velocity[2];
            if self.pml.ground_plane {
                // slide along the ground plane
                self.pm.ps.velocity =
                    pm_clip_velocity(self.pm.ps.velocity, self.pml.ground_trace.plane.normal, OVERCLIP);
            }
        }

        let mut time_left = self.pml.frametime;

        // never turn against the ground plane
        let mut numplanes = if self.pml.ground_plane {
            planes[0] = self.pml.ground_trace.plane.normal;
            1
        } else {
            0
        };

        // never turn against original velocity
        planes[numplanes] = self.pm.ps.velocity.normalized().0;
        numplanes += 1;

        let mut bumpcount = 0;
        while bumpcount < numbumps {
            // calculate position we are trying to move to
            let end = self.pm.ps.origin.ma(time_left, self.pm.ps.velocity);

            // see if we can make it there
            let trace = self.trace(self.pm.ps.origin, end);

            if trace.allsolid {
                // entity is completely trapped in another solid
                self.pm.ps.velocity[2] = 0.0; // don't build up falling damage, but allow sideways acceleration
                return true;
            }

            if trace.fraction > 0.0 {
                // actually covered some distance
                self.pm.ps.origin = trace.endpos;
            }

            if trace.fraction == 1.0 {
                break; // moved the entire distance
            }

            // save entity for contact
            self.add_touch_ent(trace.entity_num);

            time_left -= time_left * trace.fraction;

            if numplanes >= MAX_CLIP_PLANES {
                // this shouldn't really happen
                self.pm.ps.velocity = Vec3::ZERO;
                return true;
            }

            // if this is the same plane we hit before, nudge velocity out
            // along it, which fixes some epsilon issues with non-axial
            // planes
            if planes[..numplanes].iter().any(|&p| trace.plane.normal.dot(p) > 0.99) {
                self.pm.ps.velocity = trace.plane.normal + self.pm.ps.velocity;
                bumpcount += 1;
                continue;
            }
            planes[numplanes] = trace.plane.normal;
            numplanes += 1;

            // modify velocity so it parallels all of the clip planes

            // find a plane that it enters
            for i in 0..numplanes {
                let into = self.pm.ps.velocity.dot(planes[i]);
                if into >= 0.1 {
                    continue; // move doesn't interact with the plane
                }

                // see how hard we are hitting things
                if -into > self.pml.impact_speed {
                    self.pml.impact_speed = -into;
                }

                // slide along the plane
                let mut clip_velocity = pm_clip_velocity(self.pm.ps.velocity, planes[i], OVERCLIP);

                if gravity {
                    // slide along the plane
                    end_clip_velocity = pm_clip_velocity(end_velocity, planes[i], OVERCLIP);
                }

                // see if there is a second plane that the new move enters
                for j in 0..numplanes {
                    if j == i {
                        continue;
                    }
                    if clip_velocity.dot(planes[j]) >= 0.1 {
                        continue; // move doesn't interact with the plane
                    }

                    // try clipping the move to the plane
                    clip_velocity = pm_clip_velocity(clip_velocity, planes[j], OVERCLIP);

                    if gravity {
                        end_clip_velocity = pm_clip_velocity(end_clip_velocity, planes[j], OVERCLIP);
                    }

                    // see if it goes back into the first clip plane
                    if clip_velocity.dot(planes[i]) >= 0.0 {
                        continue;
                    }

                    // slide the original velocity along the crease
                    let mut dir = planes[i].cross(planes[j]);
                    dir.normalize();
                    let d = dir.dot(self.pm.ps.velocity);
                    clip_velocity = dir * d;

                    if gravity {
                        let mut dir = planes[i].cross(planes[j]);
                        dir.normalize();
                        let d = dir.dot(end_velocity);
                        end_clip_velocity = dir * d;
                    }

                    // see if there is a third plane the the new move enters
                    // (a plane with dot >= 0.1 doesn't interact with the move)
                    let third = planes[..numplanes]
                        .iter()
                        .enumerate()
                        .any(|(k, &p)| k != i && k != j && clip_velocity.dot(p) < 0.1);
                    if third {
                        // stop dead at a tripple plane interaction
                        self.pm.ps.velocity = Vec3::ZERO;
                        return true;
                    }
                }

                // if we have fixed all interactions, try another move
                self.pm.ps.velocity = clip_velocity;

                if gravity {
                    end_velocity = end_clip_velocity;
                }

                break;
            }
            bumpcount += 1;
        }

        if gravity {
            self.pm.ps.velocity = end_velocity;
        }

        // don't change velocity if in a timer (FIXME: is this correct?)
        if self.pm.ps.pm_time != 0 {
            self.pm.ps.velocity = primal_velocity;
        }

        bumpcount != 0
    }

    /// `PM_StepSlideMove`.
    pub(crate) fn step_slide_move(&mut self, gravity: bool) {
        let start_o = self.pm.ps.origin;
        let start_v = self.pm.ps.velocity;

        if !self.slide_move(gravity) {
            return; // we got exactly where we wanted to go first try
        }

        let mut down = start_o;
        down[2] -= STEPSIZE;
        let trace = self.trace(start_o, down);
        let up = Vec3::new(0.0, 0.0, 1.0);
        // never step up when you still have up velocity
        if self.pm.ps.velocity[2] > 0.0 && (trace.fraction == 1.0 || trace.plane.normal.dot(up) < 0.7) {
            return;
        }

        let mut up = start_o;
        up[2] += STEPSIZE;

        // test the player position if they were a stepheight higher
        let trace = self.trace(start_o, up);
        if trace.allsolid {
            if self.pm.debug_level != 0 {
                com_printf!("{}:bend can't step\n", crate::pmove::c_pmove());
            }
            return; // can't step up
        }

        let step_size = trace.endpos[2] - start_o[2];
        // try slidemove from this position
        self.pm.ps.origin = trace.endpos;
        self.pm.ps.velocity = start_v;

        self.slide_move(gravity);

        // push down the final amount
        let mut down = self.pm.ps.origin;
        down[2] -= step_size;
        let trace = self.trace(self.pm.ps.origin, down);
        if !trace.allsolid {
            self.pm.ps.origin = trace.endpos;
        }
        if trace.fraction < 1.0 {
            self.pm.ps.velocity = pm_clip_velocity(self.pm.ps.velocity, trace.plane.normal, OVERCLIP);
        }

        // use the step move
        let delta = self.pm.ps.origin[2] - start_o[2];
        if delta > 2.0 {
            if delta < 7.0 {
                self.add_event(EV_STEP_4);
            } else if delta < 11.0 {
                self.add_event(EV_STEP_8);
            } else if delta < 15.0 {
                self.add_event(EV_STEP_12);
            } else {
                self.add_event(EV_STEP_16);
            }
        }
        if self.pm.debug_level != 0 {
            com_printf!("{}:stepped\n", crate::pmove::c_pmove());
        }
    }
}
