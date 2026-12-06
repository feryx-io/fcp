from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="NodeAppliedView")



@_attrs_define
class NodeAppliedView:
    """ What a node's beacon says it runs on of the store
    (`fcp_core::service_health::SettingsStatus`).

        Attributes:
            version (int): The store's version it applied; 0 before it has any.
            source (str): `admin` (fetched), `last_known_good` (its cache, the admin not
                reached) or `bootstrap_only` (`FCP_SETTINGS=bootstrap-only`).
            behind (bool): Its version is older than the store's.
            pending_restart (list[str]): Restart-only keys whose stored value differs from the one it started
                with: taken at its next start.
            drift (list[str]): Keys its file still sets after the import: not applied.
            pins (list[str]): Keys its environment or command line pins: they win over the store.
            imported (bool): Whether its file has been imported.
            seen_at (str): When its beacon was last read.
            error (None | str | Unset): The last thing that went wrong fetching or applying.
     """

    version: int
    source: str
    behind: bool
    pending_restart: list[str]
    drift: list[str]
    pins: list[str]
    imported: bool
    seen_at: str
    error: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        version = self.version

        source = self.source

        behind = self.behind

        pending_restart = self.pending_restart



        drift = self.drift



        pins = self.pins



        imported = self.imported

        seen_at = self.seen_at

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "version": version,
            "source": source,
            "behind": behind,
            "pending_restart": pending_restart,
            "drift": drift,
            "pins": pins,
            "imported": imported,
            "seen_at": seen_at,
        })
        if error is not UNSET:
            field_dict["error"] = error

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        version = d.pop("version")

        source = d.pop("source")

        behind = d.pop("behind")

        pending_restart = cast(list[str], d.pop("pending_restart"))


        drift = cast(list[str], d.pop("drift"))


        pins = cast(list[str], d.pop("pins"))


        imported = d.pop("imported")

        seen_at = d.pop("seen_at")

        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        node_applied_view = cls(
            version=version,
            source=source,
            behind=behind,
            pending_restart=pending_restart,
            drift=drift,
            pins=pins,
            imported=imported,
            seen_at=seen_at,
            error=error,
        )


        node_applied_view.additional_properties = d
        return node_applied_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
